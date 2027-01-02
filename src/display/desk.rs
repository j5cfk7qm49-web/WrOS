//! Drives the graphical multi-view desk surfaces (up to 4 views) and keeps
//! each window's events on its own view.

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::Event;
use wros_wayland::{PixelSize, PointerButton, WindowConfig, WindowEvent, WindowId};

use crate::app::layout::{self, Layout, Mode, Node, Orientation};
use crate::app::outline::DeskView;
use crate::app::{App, Overlay};

use super::backend::{Backend, WaylandState};
use super::bars::Bars;
use super::keys::Keys;
use super::sway::{self, Arrange, Tiles};
use super::{InputEvent, Terminal, frame_pictures};

const BOOK_RETRY_DELAY: Duration = Duration::from_secs(1);
const OUTPUT_CHECK_FAILED: &str = "Could not check the connected screens.";

#[derive(Default)]
pub struct Desk {
    socket: Option<PathBuf>,
    companions: Vec<Terminal>,
    opening: Option<Instant>,
    opening_views: Vec<(WindowId, DeskView)>,
    discovery: Option<Discovery>,
    pending_setup: Option<PendingSetup>,
    book_retry_at: Option<Instant>,
    save_notice: Option<String>,
    flight: Option<Flight>,
    confirmed: Option<Layout>,
    confirmed_solo: Option<DeskView>,
    tiles: Option<Tiles>,
    full: Option<usize>,
    drag: Option<Drag>,
    recovery: Option<(Layout, Mode)>,
    recovery_focus: Option<DeskView>,
    deferred_closes: Vec<DeferredClose>,
    bars: Bars,
    /// The output the views are on.
    on: String,
    /// Was the last request for a view over the whole screen, bars and all?
    asked_full: Option<bool>,
    retried_room: bool,
    /// Sway has done one that leaves room for the bars.
    between_bars: bool,
    /// Sway has put a view over the whole of its screen. The others keep their bars.
    over_one_screen: bool,
    screens_changed: bool,
    output_retry: Option<(PathBuf, u8, Instant)>,
    keys: Keys,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeferredClose {
    window: WindowId,
    view: DeskView,
}

struct Discovery {
    project: PathBuf,
    purpose: DiscoveryPurpose,
    result: Receiver<io::Result<Found>>,
}

/// What sway says before anything is arranged.
struct Found {
    /// The connected screens, as a layout's setup key.
    setup: String,
    /// The one the views are on.
    on: String,
}

impl Discovery {
    fn poll(&self) -> Option<io::Result<Found>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Err(io::Error::other("screen discovery worker stopped")))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiscoveryPurpose {
    Project,
    Outputs(u8),
    Edit,
    Restore,
    Book,
}

struct PendingSetup {
    project: PathBuf,
    observed: String,
    discarded_edit: bool,
    failures: u8,
    retry_at: Option<Instant>,
}

impl PendingSetup {
    const MAX_ATTEMPTS: u8 = 3;

    fn new(project: PathBuf, observed: String) -> Self {
        Self {
            project,
            observed,
            discarded_edit: false,
            failures: 0,
            retry_at: None,
        }
    }
}

fn screen_retry_at(failures: u8) -> Instant {
    Instant::now() + Duration::from_millis(250 * u64::from(failures))
}

struct Flight {
    layout: Option<Layout>,
    mode: Mode,
    preview: bool,
    project: PathBuf,
    setup: String,
    solo_rollback: Option<(Layout, Mode)>,
    result: Receiver<io::Result<Option<Tiles>>>,
}

struct Drag {
    basis: Layout,
    orientation: Orientation,
    total: u32,
    ratio: Option<u16>,
    verified: u16,
}

impl Drag {
    fn new(basis: Layout, orientation: Orientation, total: u32, ratio: u16) -> Self {
        Self {
            basis,
            orientation,
            total,
            ratio: None,
            verified: ratio,
        }
    }

    fn preview_ratio(&self) -> Option<u16> {
        let effective = self
            .ratio?
            .clamp(layout::MIN_SHARE, 1000 - layout::MIN_SHARE);
        (effective != self.verified).then_some(effective)
    }
}

fn wayland(terminal: &Terminal) -> Option<&WaylandState> {
    match terminal.backend() {
        Backend::Wayland(state) => Some(state),
        _ => None,
    }
}

fn two_view_axis(layout: &Layout) -> Option<(Orientation, u16)> {
    if !layout.on_two_screens()
        && let Node::Container {
            orientation,
            shares,
            children,
            ..
        } = &layout.root
        && children.len() == 2
        && children.iter().all(|c| matches!(c, Node::Leaf { .. }))
    {
        return Some((*orientation, shares[0]));
    }
    None
}

impl Desk {
    pub fn new(terminal: &Terminal, app: &mut App) -> Self {
        let socket = wayland(terminal)
            .and_then(|_| std::env::var_os("SWAYSOCK"))
            .map(PathBuf::from);
        app.pair.available = socket.is_some();
        app.pair.check_screens_before_edit = app.pair.available;
        Self {
            socket,
            ..Self::default()
        }
    }

    fn open_one(&mut self, primary: &WaylandState, target: &Layout) -> io::Result<()> {
        let slot = 1 + self.companions.len();
        let Some(&app_id) = sway::VIEW_IDS.get(slot) else {
            return Err(io::Error::other("view slot limit exceeded"));
        };
        let id = primary.presenter.borrow_mut().open_window(
            WindowConfig::new(app_id, "Grimoire"),
            PixelSize {
                width: 640,
                height: 400,
            },
        )?;
        let backend = Backend::Wayland(Box::new(WaylandState::new(
            primary.presenter.clone(),
            id,
            false,
        )));
        match Terminal::new(backend) {
            Ok(terminal) => self.companions.push(terminal),
            Err(error) => {
                primary.presenter.borrow_mut().close_window(id);
                return Err(error);
            }
        }
        self.bind_opening(target, slot, id);
        self.opening = Some(Instant::now());
        Ok(())
    }

    fn bind_opening(&mut self, target: &Layout, slot: usize, window: WindowId) {
        let existing = self.confirmed.as_ref().map_or_else(
            || target.views().into_iter().take(1).collect(),
            |confirmed| confirmed_views(confirmed, slot - 1),
        );
        if let Some(view) = target.views().into_iter().find(|view| {
            !existing.contains(view)
                && !self
                    .opening_views
                    .iter()
                    .any(|(_, opening)| opening == view)
        }) {
            self.opening_views.push((window, view));
        }
    }

    fn sync_window_count(&mut self, primary: &WaylandState, target: &Layout) -> io::Result<()> {
        let wanted = target.leaf_count().saturating_sub(1);
        while self.companions.len() > wanted {
            if let Some(terminal) = self.companions.pop()
                && let Some(state) = wayland(&terminal)
            {
                state.presenter.borrow_mut().close_window(state.id);
                self.opening_views.retain(|(window, _)| *window != state.id);
                self.deferred_closes
                    .retain(|close| close.window != state.id);
            }
        }
        while self.companions.len() < wanted {
            self.open_one(primary, target)?;
        }
        Ok(())
    }

    fn close_all(&mut self) -> bool {
        let was_multi = !self.companions.is_empty();
        for terminal in self.companions.drain(..) {
            if let Some(state) = wayland(&terminal) {
                state.presenter.borrow_mut().close_window(state.id);
            }
        }
        self.opening = None;
        self.opening_views.clear();
        self.book_retry_at = None;
        self.tiles = None;
        self.confirmed = None;
        self.confirmed_solo = None;
        self.full = None;
        self.drag = None;
        self.recovery = None;
        self.recovery_focus = None;
        self.deferred_closes.clear();
        was_multi
    }

    fn submit(
        &mut self,
        app: &App,
        layout: Option<Layout>,
        preview: bool,
        solo_rollback: Option<(Layout, Mode)>,
    ) -> io::Result<()> {
        let socket = self
            .socket
            .clone()
            .ok_or_else(|| io::Error::other("sway socket missing"))?;
        let mode = app.pair.mode;
        crate::console_lock::log_desk_event(&format!(
            "arranging {} views ({mode:?}, preview {preview})",
            layout.as_ref().map_or(1, Layout::leaf_count)
        ));
        let multi = layout.clone().filter(Layout::is_multi);
        let fullscreen = if multi.is_some() {
            mode == Mode::Focus
        } else {
            self.wants_whole_screen(app)
        };
        let request = match multi {
            Some(layout) => {
                let wide = fullscreen.then(|| layout.focus_slot());
                Arrange::Layout(layout, wide)
            }
            None => Arrange::Solo {
                fullscreen,
                screen: layout
                    .as_ref()
                    .and_then(|layout| layout.screen_of(layout.focus))
                    .map(str::to_owned),
            },
        };
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("desk-sway".into())
            .spawn(move || {
                let _ = send.send(sway::arrange(&socket, request));
            })?;
        self.asked_full = Some(fullscreen);
        self.flight = Some(Flight {
            layout,
            mode,
            preview,
            project: app.project.root.clone(),
            setup: app.pair.setup_key.clone(),
            solo_rollback,
            result,
        });
        Ok(())
    }

    /// Does the view with the keyboard cover the bars, in focus mode?
    fn covers_bars(app: &App) -> bool {
        match app.pair.mode {
            Mode::Focus => true,
            Mode::Solo => app.focus_mode && app.desk_view == DeskView::Write,
            Mode::Pair => false,
        }
    }

    fn wants_whole_screen(&self, app: &App) -> bool {
        !self.bars.ready() || Self::covers_bars(app)
    }

    /// Keep the bars on every screen, and say whether the views do without.
    fn sync_bars(&mut self, primary: &WaylandState, app: &mut App) {
        let changed = !primary
            .presenter
            .borrow_mut()
            .take_output_changes()
            .is_empty();
        self.screens_changed |= changed;
        self.bars.sync(
            &primary.presenter,
            app.pair.active_setup(),
            &self.on,
            app.box_over_the_desk(),
        );
        app.bars_apart = self.bars.ready() && self.between_bars && !Self::covers_bars(app);
    }

    fn fail_to_solo(&mut self, app: &mut App) {
        let was_multi = self.close_all();
        app.pair.failed();
        app.activate_paired_view(app.pair.view_in_front(app.desk_view));
        app.msg = layout::UNAVAILABLE.into();
        if was_multi {
            if self.flight.is_none() {
                let _ = self.submit(app, None, false, None);
            } else {
                app.pair.pending = true;
            }
        }
    }

    #[track_caller]
    fn fallback_or_fail(&mut self, app: &mut App, failed_layout: &Layout, failed_mode: Mode) {
        let at = std::panic::Location::caller();
        crate::console_lock::log_desk_event(&format!(
            "falling back from {} views (desk.rs:{})",
            failed_layout.leaf_count(),
            at.line()
        ));
        self.drag = None;
        self.deferred_closes.clear();
        app.pair.clear_confirmed_rects();
        // A preview is temporary. The last confirmed arrangement is the recovery target.
        let next_focus = std::mem::take(&mut self.recovery_focus);
        if !self
            .recovery
            .as_ref()
            .is_some_and(|(layout, _)| same_placement(Some(layout), Some(failed_layout)))
            && let Some(mut prev) = self.confirmed.clone()
            && (!same_placement(Some(failed_layout), Some(&prev))
                || failed_mode != self.confirmed_mode())
        {
            if let Some(focus) = app.pair.saved.as_ref().map(|layout| layout.focus)
                && (focus != failed_layout.focus || next_focus == Some(focus))
                && prev.contains(focus)
            {
                prev.go_to(focus);
            }
            self.restore_arrangement(app, prev, self.confirmed_mode());
            return;
        }
        self.fail_to_solo(app);
    }

    fn restore_arrangement(&mut self, app: &mut App, mut layout: Layout, mode: Mode) {
        if layout.contains(DeskView::Read)
            && let Some(requested) = &app.pair.saved
            && requested.contains(DeskView::Read)
        {
            layout.book.clone_from(&requested.book);
        }
        self.recovery = Some((layout.clone(), mode));
        app.pair.go_back_to(&layout);
        app.pair.saved = Some(layout);
        app.pair.mode = mode;
        app.pair.pending = true;
    }

    fn confirmed_mode(&self) -> Mode {
        if self.full.is_some() {
            Mode::Focus
        } else {
            Mode::Pair
        }
    }

    pub fn tick(&mut self, terminal: &Terminal, app: &mut App) {
        let (Some(primary), Some(socket)) = (wayland(terminal), &self.socket) else {
            return;
        };
        self.keys.follow(socket);
        self.sync_bars(primary, app);
        let Some(layout) = self.tick_state(app) else {
            return;
        };
        if self.sync_window_count(primary, &layout).is_err() {
            self.fallback_or_fail(app, &layout, app.pair.mode);
            return;
        }
        if let Some(since) = self.opening {
            let all_mapped = self.companions.iter().all(|c| {
                wayland(c).is_some_and(|companion| {
                    primary
                        .presenter
                        .borrow()
                        .window(companion.id)
                        .is_some_and(|slot| slot.presented_frames != 0)
                })
            });
            if !all_mapped {
                if since.elapsed() >= Duration::from_secs(1) {
                    self.fallback_or_fail(app, &layout, app.pair.mode);
                }
                return;
            }
            self.opening = None;
        }
        let (mut target, preview) = if let Some(drag) = &self.drag {
            let Some(ratio) = drag.preview_ratio() else {
                return;
            };
            let mut target = drag.basis.clone();
            if let Node::Container { shares, .. } = &mut target.root
                && shares.len() == 2
            {
                shares[0] = ratio;
                shares[1] = 1000 - ratio;
            }
            (target, true)
        } else {
            (layout, false)
        };
        if app.pair.pending
            || preview
            || !same_placement(self.confirmed.as_ref(), Some(&target))
            || self.tiles.is_none()
        {
            if !target.contains(target.focus) {
                target.focus = target.views()[0];
            }
            if self
                .submit(app, Some(target.clone()), preview, None)
                .is_err()
            {
                self.fallback_or_fail(app, &target, app.pair.mode);
            }
        }
    }

    pub(crate) fn tick_state(&mut self, app: &mut App) -> Option<Layout> {
        // A project switch constructs a fresh App. Its Wayland connection is
        // still the one owned by this desk.
        app.pair.available = true;
        app.pair.check_screens_before_edit = self.socket.is_some();
        if !self.restore_pending_setup(app) {
            return None;
        }
        if self.pending_setup.is_none()
            && (self.flight.is_none() || !app.pair.project_is(&app.project.root))
            && !self.poll_discovery(app)
        {
            return None;
        }
        if let Some(flight) = &self.flight {
            let result = match flight.result.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err(io::Error::other("sway worker stopped")),
            };
            if let Err(err) = &result {
                crate::console_lock::log_desk_event(&format!("arranging the desk failed: {err}"));
            }
            let flight = self.flight.take()?;
            // True whichever project or screens the request was for.
            self.between_bars = result.is_ok()
                && (self.asked_full == Some(false)
                    || (flight.mode == Mode::Focus
                        && flight.layout.as_ref().is_some_and(Layout::on_two_screens)));
            if let Ok(Some(tiles)) = &result {
                self.on.clone_from(&tiles.on);
                app.pair.on.clone_from(&tiles.on);
            }
            self.over_one_screen =
                result.is_ok() && self.asked_full == Some(true) && !self.on.is_empty();
            let expected_companions = flight
                .layout
                .as_ref()
                .map_or(0, |l| l.leaf_count().saturating_sub(1));
            if flight.project == app.project.root
                && flight.setup == app.pair.setup_key
                && (flight.layout.is_none() || self.companions.len() == expected_companions)
            {
                let matching = app.pair.mode == flight.mode
                    && same_placement(app.pair.saved.as_ref(), flight.layout.as_ref());
                match result {
                    Err(_) => {
                        app.pair.clear_confirmed_rects();
                        if flight.mode == Mode::Solo
                            && app.pair.mode == Mode::Solo
                            && self.asked_full == Some(false)
                        {
                            if !std::mem::replace(&mut self.retried_room, true)
                                && self
                                    .submit(
                                        app,
                                        flight.layout.clone(),
                                        false,
                                        flight.solo_rollback.clone(),
                                    )
                                    .is_ok()
                            {
                                return None;
                            }
                            // The view can't make room for the bars, so it draws its own.
                            // The next request puts it over the whole screen again.
                            self.bars.fail();
                            flight.solo_rollback.as_ref()?;
                        }
                        let stale_preview = flight.preview
                            && self.drag.as_ref().is_none_or(|drag| {
                                app.pair.mode != Mode::Pair
                                    || !same_placement(app.pair.saved.as_ref(), Some(&drag.basis))
                            });
                        if ((!flight.preview && !matching) || stale_preview)
                            && app.pair.mode != Mode::Solo
                        {
                            if let (Some(failed), Some(requested)) =
                                (&flight.layout, &app.pair.saved)
                                && failed.focus != requested.focus
                            {
                                self.recovery_focus = Some(requested.focus);
                            }
                            self.recovery = None;
                            app.pair.pending = true;
                        } else if flight.mode != app.pair.mode && app.pair.mode == Mode::Solo {
                            // A newer solo request must still make the primary fullscreen.
                            app.pair.pending = true;
                        } else if matching && let Some((layout, mode)) = flight.solo_rollback {
                            self.restore_arrangement(app, layout, mode);
                        } else if matching
                            && flight.mode == Mode::Solo
                            && !app.pair.pending
                            && app.pair.book_save_pending
                        {
                            self.book_check_failed(app);
                        } else if let Some(layout) = &flight.layout {
                            self.fallback_or_fail(app, layout, flight.mode);
                        } else {
                            self.fail_to_solo(app);
                        }
                        return None;
                    }
                    Ok(tiles) => {
                        self.retried_room = false;
                        let observed_setup = tiles
                            .as_ref()
                            .filter(|t| !t.outputs.is_empty())
                            .map(|t| layout::format_setup_key(&t.outputs));
                        if self.pending_setup.is_none()
                            && let Some(setup) = observed_setup.filter(|key| key != &flight.setup)
                        {
                            // A screen changed during the request. Reload for the actual setup
                            // before any result can write its layout under that setup's key.
                            match self.load_observed_setup(app, &flight, setup) {
                                Ok(true) => return None,
                                // The review can still expand into this geometry.
                                Ok(false) => {}
                                Err(notice) => {
                                    self.fail_to_solo(app);
                                    app.msg = notice;
                                    return None;
                                }
                            }
                        }
                        let restored = !flight.preview
                            && self.recovery.take().is_some_and(|(layout, mode)| {
                                same_placement(flight.layout.as_ref(), Some(&layout))
                                    && flight.mode == mode
                            });
                        self.full = if flight.mode == Mode::Focus {
                            tiles.as_ref().map(|t| t.focus)
                        } else {
                            None
                        };
                        app.pair.clear_confirmed_rects();
                        if flight.mode == Mode::Pair
                            && let (Some(layout), Some(tiles)) = (&flight.layout, &tiles)
                        {
                            confirm_tile_rects(app, layout, tiles);
                        }
                        self.tiles = tiles;
                        self.confirmed_solo = flight
                            .layout
                            .as_ref()
                            .filter(|_| flight.mode == Mode::Solo)
                            .map(|layout| layout.focus);
                        if let Some(layout) = flight.layout.as_ref().filter(|l| l.is_multi()) {
                            if matching {
                                app.activate_paired_view(layout.focus);
                            }
                            if !layout.contains(DeskView::Read)
                                || self.full.is_some() && layout.focus != DeskView::Read
                            {
                                app.retire_paired_reader_pictures();
                            }
                            if !flight.preview {
                                self.confirmed = Some(layout.clone());
                                self.opening_views.clear();
                            } else if let Some(drag) = &mut self.drag
                                && let Some((_, ratio)) = two_view_axis(layout)
                            {
                                drag.verified = ratio;
                            }
                        }
                        let solo = flight.layout.is_none() && app.pair.mode == Mode::Solo;
                        if !flight.preview {
                            if matching {
                                self.recovery_focus = None;
                                if self.pending_setup.is_some() {
                                    app.pair.pending = false;
                                } else {
                                    self.remember_arrangement(app, restored);
                                }
                            } else if solo {
                                // A temporary solo view keeps its desk arrangement for later.
                                app.pair.pending = false;
                            }
                            if let Some(confirmed) = &self.confirmed {
                                let pending = std::mem::take(&mut self.deferred_closes);
                                apply_deferred_closes(app, pending, confirmed, |window| {
                                    self.companions
                                        .iter()
                                        .any(|t| wayland(t).is_some_and(|state| state.id == window))
                                });
                            }
                        }
                    }
                }
            } else if result.is_err() {
                self.asked_full = None;
                self.retried_room = false;
            }
        }

        if self.pending_setup.is_none() && self.discovery.is_none() && self.check_outputs(app) {
            return None;
        }
        if self.pending_setup.is_none()
            && !app.pair.edits_waiting_for_screens.is_empty()
            && !self.poll_discovery(app)
        {
            return None;
        }
        if app.active_layout_includes_read()
            && let Some(hash) = app.paired_epub_hash()
        {
            app.pair.remember_book(Some(hash));
        }
        let book_check_due = app.pair.book_save_pending
            && self
                .book_retry_at
                .is_none_or(|deadline| Instant::now() >= deadline);
        if self.socket.is_some()
            && self.pending_setup.is_none()
            && self.discovery.is_none()
            && book_check_due
            && self.applied_placement_matches(app)
        {
            if self.start_discovery(app, DiscoveryPurpose::Book) {
                return None;
            }
            self.book_check_failed(app);
        }
        if app.pair.mode == Mode::Solo {
            app.pair.clear_confirmed_rects();
            if app.desk_view != DeskView::Read {
                app.retire_paired_reader_pictures();
            }
            let survivor = app
                .pair
                .saved
                .clone()
                .filter(|layout| !layout.is_multi() && layout.focus == app.desk_view);
            // Closing the surfaces also clears their live input mapping. Keep
            // the old arrangement only as a rollback target for this request.
            let rollback = if app.pair.pending && survivor.is_some() {
                self.confirmed
                    .clone()
                    .map(|layout| (layout, self.confirmed_mode()))
            } else {
                None
            };
            let needs_verification = app.pair.pending
                || self.socket.is_some()
                    && survivor.is_some()
                    && book_check_due
                    && self.confirmed_solo.is_none();
            let room_changed = self.asked_full.unwrap_or(true) != self.wants_whole_screen(app);
            if !self.companions.is_empty()
                || self.confirmed.is_some()
                || needs_verification
                || room_changed
            {
                self.close_all();
                if self.submit(app, survivor, false, rollback.clone()).is_err() {
                    if let Some((layout, mode)) = rollback {
                        self.restore_arrangement(app, layout, mode);
                    } else if !app.pair.pending && app.pair.book_save_pending {
                        self.book_check_failed(app);
                    }
                }
            }
            return None;
        }
        self.cancel_stale_drag(app);
        app.pair.saved.clone().filter(Layout::is_multi)
    }

    fn applied_placement_matches(&self, app: &App) -> bool {
        if app.pair.pending || self.flight.is_some() {
            return false;
        }
        let Some(layout) = &app.pair.saved else {
            return false;
        };
        if app.pair.mode == Mode::Solo {
            !layout.is_multi()
                && self.confirmed_solo == Some(app.desk_view)
                && layout.focus == app.desk_view
        } else {
            app.pair.mode == self.confirmed_mode()
                && same_placement(self.confirmed.as_ref(), Some(layout))
        }
    }

    fn remember_arrangement(&mut self, app: &mut App, restored: bool) {
        if let Err(error) = app.pair.confirmation() {
            if app.pair.book_save_pending {
                self.book_retry_at = Some(Instant::now() + BOOK_RETRY_DELAY);
            }
            app.msg = format!("Could not remember this arrangement · {error}");
            self.save_notice = Some(app.msg.clone());
        } else {
            self.book_retry_at = None;
            if self.save_notice.take().as_ref() == Some(&app.msg) {
                app.msg.clear();
            }
            if same_placement(self.confirmed.as_ref(), app.pair.saved.as_ref())
                && let (Some(confirmed), Some(saved)) = (&mut self.confirmed, &app.pair.saved)
            {
                confirmed.book.clone_from(&saved.book);
            }
            if restored {
                app.msg = "Could not apply layout. Restored the previous arrangement.".into();
            }
        }
    }

    fn book_check_failed(&mut self, app: &mut App) {
        self.book_retry_at = Some(Instant::now() + BOOK_RETRY_DELAY);
        app.msg = "Could not check the connected screens to remember this EPUB.".into();
    }

    pub fn checking_screens(&self) -> bool {
        self.discovery.is_some()
    }

    fn check_outputs(&mut self, app: &mut App) -> bool {
        let failures = if std::mem::take(&mut self.screens_changed) {
            0
        } else if let Some((project, failures, retry_at)) = &self.output_retry {
            if project != &app.project.root {
                self.output_retry = None;
                return false;
            }
            if Instant::now() < *retry_at {
                return false;
            }
            *failures
        } else {
            return false;
        };
        self.output_retry = None;
        if self.start_discovery(app, DiscoveryPurpose::Outputs(failures)) {
            return true;
        }
        self.output_check_failed(app, failures);
        false
    }

    fn output_check_failed(&mut self, app: &mut App, failures: u8) {
        app.msg = OUTPUT_CHECK_FAILED.into();
        let failures = failures + 1;
        if failures < PendingSetup::MAX_ATTEMPTS {
            self.output_retry = Some((
                app.project.root.clone(),
                failures,
                screen_retry_at(failures),
            ));
        }
    }

    fn found_on(&mut self, app: &mut App, on: &str, setup: &str) {
        app.pair.found_on(on, setup);
        self.on.clone_from(&app.pair.on);
    }

    fn poll_discovery(&mut self, app: &mut App) -> bool {
        if let Some(discovery) = self.discovery.take() {
            let Some(result) = discovery.poll() else {
                self.discovery = Some(discovery);
                return false;
            };
            if discovery.project == app.project.root
                && (discovery.purpose != DiscoveryPurpose::Edit
                    || !app.pair.edits_waiting_for_screens.is_empty()
                    || !app.pair.project_is(&app.project.root))
            {
                if let Ok(Found { setup, on }) = result {
                    self.found_on(app, &on, &setup);
                    let same_setup = app.pair.project_setup_is(&app.project.root, &setup);
                    match self.load_project(app, setup) {
                        Ok(true) => {
                            if matches!(discovery.purpose, DiscoveryPurpose::Outputs(_))
                                && app.msg == OUTPUT_CHECK_FAILED
                            {
                                app.msg.clear();
                            }
                            if same_setup
                                && discovery.purpose == DiscoveryPurpose::Book
                                && self.applied_placement_matches(app)
                            {
                                self.remember_arrangement(app, false);
                            }
                            Self::replay_screen_edits(app);
                        }
                        Ok(false) => return false,
                        Err(notice) => {
                            if discovery.purpose == DiscoveryPurpose::Book {
                                self.book_retry_at = Some(Instant::now() + BOOK_RETRY_DELAY);
                            }
                            app.pair.edits_waiting_for_screens.clear();
                            app.msg = notice;
                            return true;
                        }
                    }
                } else {
                    if !app.pair.project_is(&app.project.root) {
                        let _ = self.load_project(app, layout::DEFAULT_SETUP.into());
                    }
                    if discovery.purpose == DiscoveryPurpose::Book {
                        self.book_check_failed(app);
                    } else if discovery.purpose == DiscoveryPurpose::Edit {
                        app.pair.edits_waiting_for_screens.clear();
                        app.msg = "Could not check the connected screens. Try again.".into();
                    } else if let DiscoveryPurpose::Outputs(failures) = discovery.purpose {
                        self.output_check_failed(app, failures);
                    }
                }
            }
        }
        let for_edit = !app.pair.edits_waiting_for_screens.is_empty();
        if !for_edit && app.pair.project_is(&app.project.root) {
            return true;
        }
        let purpose = if for_edit {
            DiscoveryPurpose::Edit
        } else {
            DiscoveryPurpose::Project
        };
        if self.start_discovery(app, purpose) {
            return false;
        }
        if for_edit {
            app.pair.edits_waiting_for_screens.clear();
            app.msg = "Could not check the connected screens. Try again.".into();
        }
        if !app.pair.project_is(&app.project.root) {
            let _ = self.load_project(app, layout::DEFAULT_SETUP.into());
        }
        true
    }

    fn start_discovery(&mut self, app: &App, purpose: DiscoveryPurpose) -> bool {
        let Some(socket) = self.socket.clone() else {
            return false;
        };
        let (send, result) = mpsc::sync_channel(1);
        if std::thread::Builder::new()
            .name("desk-sway-outputs".into())
            .spawn(move || {
                let found = sway::outputs(&socket).and_then(|(outputs, on)| {
                    if outputs.is_empty() {
                        Err(io::Error::other("sway reported no screens"))
                    } else {
                        let setup = layout::format_setup_key(&outputs);
                        Ok(Found { setup, on })
                    }
                });
                let _ = send.send(found);
            })
            .is_ok()
        {
            self.discovery = Some(Discovery {
                project: app.project.root.clone(),
                purpose,
                result,
            });
            return true;
        }
        false
    }

    fn replay_screen_edits(app: &mut App) {
        for edit in std::mem::take(&mut app.pair.edits_waiting_for_screens) {
            app.apply_screen_edit(edit.command, edit.view, &edit.setup);
        }
    }

    fn restore_pending_setup(&mut self, app: &mut App) -> bool {
        let Some(pending) = &mut self.pending_setup else {
            return true;
        };
        if pending.project != app.project.root {
            self.pending_setup = None;
            return true;
        }
        let discovery = self
            .discovery
            .as_ref()
            .filter(|d| d.purpose == DiscoveryPurpose::Restore);
        if app.paired_epub_blocks_setup_restore() {
            // If another panel opened during rediscovery, ask again after it closes.
            if discovery.is_some() {
                self.discovery = None;
            }
            return true;
        }
        if self.socket.is_none() {
            let setup = pending.observed.clone();
            self.finish_setup_restore(app, setup);
            return true;
        }
        if let Some(discovery) = discovery {
            let Some(result) = discovery.poll() else {
                return false;
            };
            self.discovery = None;
            match result {
                Ok(Found { setup, on }) => {
                    self.found_on(app, &on, &setup);
                    self.finish_setup_restore(app, setup);
                }
                Err(_) => return self.retry_setup_restore(app),
            }
            return true;
        }
        if pending.failures == PendingSetup::MAX_ATTEMPTS {
            if app.pair.edits_waiting_for_screens.is_empty() {
                return true;
            }
            pending.failures = 0;
            pending.retry_at = None;
        }
        if pending
            .retry_at
            .is_some_and(|deadline| Instant::now() < deadline)
        {
            return false;
        }
        // Let the old worker finish moving windows, then ignore its observation.
        // The fresh query and any new arrangement must come after it.
        if let Some(flight) = &self.flight {
            if matches!(flight.result.try_recv(), Err(TryRecvError::Empty)) {
                return false;
            }
            self.flight = None;
            self.drag = None;
            app.pair.clear_confirmed_rects();
            app.pair.pending = true;
        }
        self.discovery = None;
        if self.start_discovery(app, DiscoveryPurpose::Restore) {
            return false;
        }
        self.retry_setup_restore(app)
    }

    fn retry_setup_restore(&mut self, app: &mut App) -> bool {
        let Some(pending) = &mut self.pending_setup else {
            return true;
        };
        pending.failures += 1;
        if pending.failures == PendingSetup::MAX_ATTEMPTS {
            app.pair.edits_waiting_for_screens.clear();
            app.msg =
                "Could not check the connected screens. Open or close a view to try again.".into();
            true
        } else {
            pending.retry_at = Some(screen_retry_at(pending.failures));
            false
        }
    }

    fn finish_setup_restore(&mut self, app: &mut App, setup: String) {
        let same_setup = app.pair.project_setup_is(&app.project.root, &setup);
        let discarded_edit = !same_setup
            && self
                .pending_setup
                .as_ref()
                .is_some_and(|p| p.discarded_edit);
        let previous_notice = discarded_edit.then(|| app.msg.clone());
        match self.load_project(app, setup) {
            Ok(true) => {
                self.pending_setup = None;
                if same_setup && self.applied_placement_matches(app) {
                    self.remember_arrangement(app, false);
                }
                Self::replay_screen_edits(app);
                if let Some(previous_notice) = previous_notice {
                    Self::report_discarded_edit(app, &previous_notice);
                }
            }
            Ok(false) => {}
            Err(notice) => {
                if let Some(pending) = &mut self.pending_setup {
                    pending.failures = PendingSetup::MAX_ATTEMPTS;
                }
                app.pair.edits_waiting_for_screens.clear();
                app.msg = notice;
            }
        }
    }

    fn load_observed_setup(
        &mut self,
        app: &mut App,
        flight: &Flight,
        setup: String,
    ) -> Result<bool, String> {
        let discarded_edit = !flight.preview
            && self.confirmed.as_ref().is_some_and(|previous| {
                [flight.layout.as_ref(), app.pair.saved.as_ref()]
                    .into_iter()
                    .flatten()
                    .any(|request| request.trees() != previous.trees())
            });
        if !discarded_edit {
            return self.load_project(app, setup);
        }
        let previous_notice = app.msg.clone();
        let loaded = self.load_project(app, setup);
        match loaded {
            Ok(true) => Self::report_discarded_edit(app, &previous_notice),
            Ok(false) => {
                if let Some(pending) = &mut self.pending_setup {
                    pending.discarded_edit = true;
                }
            }
            Err(_) => {}
        }
        loaded
    }

    fn report_discarded_edit(app: &mut App, previous_notice: &str) {
        const RETRY: &str = "Screens changed. Try the layout change again.";
        if app.msg == previous_notice || app.msg.is_empty() {
            app.msg = RETRY.into();
        } else {
            app.msg = format!("{RETRY} {}", app.msg);
        }
    }

    /// Returns false while an EPUB dialog or reader panel keeps this desk on screen.
    pub(crate) fn load_project(&mut self, app: &mut App, setup: String) -> Result<bool, String> {
        if app.pair.project_setup_is(&app.project.root, &setup) {
            return Ok(true);
        }
        if app.paired_epub_blocks_setup_restore() {
            self.pending_setup = Some(PendingSetup::new(app.project.root.clone(), setup));
            return Ok(false);
        }
        let switching_setup = app.pair.project_is(&app.project.root);
        if switching_setup {
            app.save_paired_epub_place()?;
        }
        app.pair.use_project(&app.project.root, setup);
        self.retried_room = false;
        let was_multi = self.close_all();
        if let Some(layout) = app.pair.saved.clone() {
            restore_saved_layout(app, &layout);
        } else if switching_setup {
            app.restore_paired_epub(None);
        }
        if (was_multi || switching_setup) && app.pair.mode == Mode::Solo {
            app.pair.pending = true;
        }
        Ok(true)
    }

    fn cancel_stale_drag(&mut self, app: &App) {
        if self.drag.as_ref().is_some_and(|drag| {
            app.pair.mode != Mode::Pair
                || !same_placement(app.pair.saved.as_ref(), Some(&drag.basis))
        }) {
            self.drag = None;
        }
    }

    pub fn draw(&mut self, primary: &mut Terminal, app: &mut App) -> Option<io::Result<()>> {
        self.bars
            .draw(app, !Self::covers_bars(app), self.over_one_screen);
        if self.companions.is_empty() {
            return None;
        }
        let Some(layout) = self.confirmed.clone() else {
            for companion in &mut self.companions {
                if companion.draw(|_| {}).is_err() {
                    self.fail_to_solo(app);
                    break;
                }
            }
            return None;
        };
        let views = confirmed_views(&layout, self.companions.len());
        for companion in self
            .companions
            .iter_mut()
            .skip(views.len().saturating_sub(1))
        {
            if companion.draw(|_| {}).is_err() {
                self.fail_to_solo(app);
                return None;
            }
        }
        let primary_grip = if self.full.is_none() {
            two_view_axis(&layout).map(|(ori, _)| ori)
        } else {
            None
        };
        if let Some(slot) = self.full.filter(|&slot| slot < views.len()) {
            let popup_on_other_screen = app.bars_apart;
            // The views on another screen are still between their bars.
            app.bars_apart = self.bars.ready() && self.between_bars;
            for (other, &view) in views.iter().enumerate() {
                if other == slot || !apart(&layout, &views, self.full, view) {
                    continue;
                }
                let drawn = match other.checked_sub(1) {
                    None => draw_view(primary, app, (view, None), true, false),
                    Some(at) => draw_view(&mut self.companions[at], app, (view, None), true, false),
                };
                if drawn.is_err() {
                    self.fail_to_solo(app);
                    return None;
                }
            }
            app.bars_apart = popup_on_other_screen;
            if slot == 0 {
                return Some(draw_view(primary, app, (views[0], None), false, true));
            }
            if let Some(companion) = self.companions.get_mut(slot - 1)
                && draw_view(companion, app, (views[slot], None), false, true).is_ok()
            {
                return Some(Ok(()));
            }
            self.fail_to_solo(app);
            return None;
        }
        // Draw all inactive views first, then the active view last so App's hit targets
        // belong to the focused view.
        let active_slot = views.iter().position(|&v| v == app.desk_view).unwrap_or(0);
        for slot in 0..views.len() {
            if slot == active_slot {
                continue;
            }
            let grip = (slot == 0).then_some(primary_grip).flatten();
            let res = if slot == 0 {
                draw_view(primary, app, (views[0], grip), true, false)
            } else {
                draw_view(
                    &mut self.companions[slot - 1],
                    app,
                    (views[slot], None),
                    true,
                    false,
                )
            };
            if let Err(err) = res {
                if slot == 0 {
                    return Some(Err(err));
                }
                self.fail_to_solo(app);
                return None;
            }
        }
        let grip = (active_slot == 0).then_some(primary_grip).flatten();
        if active_slot == 0 {
            Some(draw_view(primary, app, (views[0], grip), true, false))
        } else if draw_view(
            &mut self.companions[active_slot - 1],
            app,
            (views[active_slot], None),
            true,
            false,
        )
        .is_ok()
        {
            Some(Ok(()))
        } else {
            self.fail_to_solo(app);
            None
        }
    }

    fn slot_for_window(&self, primary: &Terminal, win: wros_wayland::WindowId) -> Option<usize> {
        if wayland(primary).is_some_and(|state| state.id == win) {
            return Some(0);
        }
        for (i, companion) in self.companions.iter().enumerate() {
            if wayland(companion).is_some_and(|state| state.id == win) {
                return Some(i + 1);
            }
        }
        None
    }

    fn close_slot(&mut self, app: &mut App, slot: usize, window: WindowId) {
        if let Some((_, view)) = self.opening_views.iter().find(|(id, _)| *id == window) {
            self.deferred_closes.retain(|close| close.window != window);
            self.deferred_closes.push(DeferredClose {
                window,
                view: *view,
            });
        } else if let Some(view) = self
            .confirmed
            .as_ref()
            .and_then(|layout| layout.views().get(slot).copied())
        {
            close_requested_view(app, view);
        }
    }

    pub fn input(
        &mut self,
        primary: &mut Terminal,
        app: &mut App,
        input: InputEvent,
    ) -> Option<Event> {
        let InputEvent::Wayland(event) = input else {
            let InputEvent::Terminal(event) = input else {
                return None;
            };
            return Some(event);
        };
        // Every move passes here, including the ones between redraws.
        if let WindowEvent::PointerMove { pixel: (x, y), .. } = &event {
            app.page_view.in_cell = Some((x.rem_euclid(8) as u16, y.rem_euclid(16) as u16));
        }
        if let Some(passed_on) = self.bars.input(app, &event) {
            return passed_on;
        }
        let slot = self.slot_for_window(primary, event.window())?;
        if app.bars_apart
            && app.overlay.is_menu()
            && matches!(event, WindowEvent::PointerButton { pressed: true, .. })
        {
            // A click away from a menu closes it, and does nothing else.
            app.close_menu();
            return None;
        }
        let is_primary = slot == 0;
        if matches!(event, WindowEvent::CloseRequested { .. }) && !is_primary {
            self.close_slot(app, slot, event.window());
            return None;
        }
        if self.divider(primary, app, &event, is_primary) {
            return None;
        }
        let Some(layout) = self.confirmed.clone() else {
            if is_primary
                && app.desk_view == DeskView::Read
                && !app.pair_modal()
                && app.on_read_pdf_pointer(&event)
            {
                return None;
            }
            return is_primary
                .then(|| wros_wayland::to_crossterm_event(&event))
                .flatten();
        };
        let views = layout.views();
        let &view = views.get(slot)?;
        if let WindowEvent::Resized { pixels, .. } = event
            && self.flight.is_none()
            && self.full.is_none()
            && let Some(tiles) = &self.tiles
            && let Some(tile_rect) = tiles.slots.get(slot)
        {
            let state = if is_primary {
                wayland(primary)
            } else {
                self.companions.get(slot - 1).and_then(wayland)
            };
            let scale = state
                .and_then(|state| {
                    state
                        .presenter
                        .borrow()
                        .window(state.id)
                        .map(|slot| slot.scale)
                })
                .unwrap_or(1);
            if pixels.width / scale != tile_rect.width || pixels.height / scale != tile_rect.height
            {
                self.drag = None;
                app.pair.clear_confirmed_rects();
                app.pair.pending = true;
            }
            return None;
        }
        if self.full.is_some_and(|wide| wide != slot) && !apart(&layout, &views, self.full, view) {
            return None;
        }
        if !requested_view(app, view) {
            return None;
        }
        let modal = app.pair_modal();
        if app.box_in_view()
            && crate::ui::narrow_desk_tile(app.screen.0, app.screen.1)
            && let Some(input @ (Event::Key(_) | Event::Mouse(_) | Event::Paste(_))) =
                wros_wayland::to_crossterm_event(&event)
        {
            return notice_input(app, true, input);
        }
        if let Some(wide) = self.full {
            // As it was drawn: a view on another screen stands between the bars there.
            app.bars_apart = if slot == wide {
                self.bars.box_elsewhere(app)
            } else {
                self.bars.ready() && self.between_bars
            };
        }
        let tiled = self.full.is_none();
        let primary_grip = two_view_axis(&layout).filter(|_| tiled).map(|(ori, _)| ori);
        let window = if is_primary {
            Some(&*primary)
        } else {
            self.companions.get(slot - 1)
        };
        if !modal
            && window
                .and_then(|terminal| terminal.size().ok())
                .is_some_and(|size| {
                    let grip = if is_primary && tiled {
                        primary_grip
                    } else {
                        None
                    };
                    crate::ui::desk_tile_notice(size.width, size.height, grip, tiled, false)
                })
        {
            if view != app.desk_view {
                if matches!(event, WindowEvent::FocusLost { .. }) {
                    return None;
                }
                activate_view_from_input(app, view, &event);
            }
            return wros_wayland::to_crossterm_event(&event)
                .and_then(|input| notice_input(app, false, input));
        }
        if view != app.desk_view {
            if app.pair_modal() {
                // Sway can focus the clicked tile before the app sees the click.
                // Return focus to the box and accept keys while IPC catches up.
                if matches!(event, WindowEvent::FocusGained { .. }) {
                    app.pair.pending = true;
                }
                if matches!(event, WindowEvent::Key { .. }) {
                    return wros_wayland::to_crossterm_event(&event);
                }
                return None;
            }
            match event {
                WindowEvent::PointerScroll {
                    cell,
                    vertical,
                    horizontal,
                    ..
                } if vertical != 0 || horizontal != 0 => {
                    let (target, grip) = if is_primary {
                        (Some(primary), primary_grip)
                    } else {
                        (self.companions.get_mut(slot - 1), None)
                    };
                    if let Some(target) = target {
                        draw_view(target, app, (view, grip), true, false).ok()?;
                        let active = app.desk_view;
                        app.desk_view = view;
                        if !(view == DeskView::Read && app.on_read_pdf_pointer(&event))
                            && vertical != 0
                        {
                            app.on_scroll(cell.column, cell.row, vertical > 0);
                        }
                        app.desk_view = active;
                    }
                    return None;
                }
                _ => {
                    if !route_inactive_input(app, view, &event, App::on_read_pdf_pointer) {
                        return None;
                    }
                    if matches!(event, WindowEvent::PointerButton { .. }) {
                        let target = if is_primary {
                            Some(primary)
                        } else {
                            self.companions.get_mut(slot - 1)
                        };
                        if let Some(target) = target {
                            let grip = is_primary.then_some(primary_grip).flatten();
                            if draw_view(target, app, (view, grip), true, false).is_err() {
                                return None;
                            }
                        }
                    }
                }
            }
        }
        if view == DeskView::Read && !modal && app.on_read_pdf_pointer(&event) {
            return None;
        }
        wros_wayland::to_crossterm_event(&event)
    }

    fn divider(
        &mut self,
        primary: &Terminal,
        app: &mut App,
        event: &WindowEvent,
        first: bool,
    ) -> bool {
        self.cancel_stale_drag(app);
        if self.drag_input(app, event, first) {
            return true;
        }
        let (Some(layout), Some(tiles), Some(state)) =
            (&self.confirmed, &self.tiles, wayland(primary))
        else {
            return false;
        };
        let Some((orientation, ratio)) = two_view_axis(layout) else {
            return false;
        };
        if !first
            || self.full.is_some()
            || app.pair_modal()
            || app.pair.mode != Mode::Pair
            || app.pair.saved.as_ref() != Some(layout)
        {
            return false;
        }
        let WindowEvent::PointerButton {
            cell,
            button: PointerButton::Left,
            pressed: true,
            ..
        } = event
        else {
            return false;
        };
        let presenter = state.presenter.borrow();
        let Some(slot) = presenter.window(state.id) else {
            return false;
        };
        let (at, edge, span) = match orientation {
            Orientation::Horizontal => (cell.column, slot.cell_size.columns, tiles.total.width),
            Orientation::Vertical => (cell.row, slot.cell_size.rows, tiles.total.height),
        };
        if at != edge.saturating_sub(1) || span == 0 {
            return false;
        }
        self.drag = Some(Drag::new(layout.clone(), orientation, span, ratio));
        true
    }

    fn drag_input(&mut self, app: &mut App, event: &WindowEvent, first: bool) -> bool {
        if let Some(drag) = &mut self.drag {
            match event {
                WindowEvent::PointerMove { pixel, .. } if first => {
                    let axis = if drag.orientation == Orientation::Horizontal {
                        pixel.0
                    } else {
                        pixel.1
                    };
                    let size = u32::try_from(axis).unwrap_or(0).min(drag.total);
                    drag.ratio = Some(
                        u16::try_from(u64::from(size) * 1000 / u64::from(drag.total))
                            .unwrap_or(999)
                            .clamp(1, 999),
                    );
                    return true;
                }
                WindowEvent::PointerButton {
                    button: PointerButton::Left,
                    pressed: false,
                    ..
                } if first => {
                    let ratio = drag.ratio;
                    self.drag = None;
                    if let Some(ratio) = ratio {
                        app.pair.drag(ratio);
                    }
                    return true;
                }
                WindowEvent::Key {
                    keysym: 0xff1b,
                    pressed: true,
                    ..
                } => {
                    app.pair.pending |= drag.ratio.is_some();
                    self.drag = None;
                    return true;
                }
                WindowEvent::FocusLost { .. } | WindowEvent::PointerLeft { .. } if first => {
                    app.pair.pending |= drag.ratio.is_some();
                    self.drag = None;
                }
                _ => {}
            }
        }
        false
    }
}

pub(crate) fn restore_saved_layout(app: &mut App, layout: &Layout) {
    for view in layout.all_views() {
        if let Err(error) = app.prepare_paired_view(view) {
            app.pair.failed();
            app.msg = format!("{} {error}", layout::UNAVAILABLE);
            return;
        }
    }
    let book = layout
        .book
        .as_deref()
        .filter(|_| layout.holds(DeskView::Read));
    app.restore_paired_epub(book);
    if !layout.is_multi() {
        app.activate_paired_view(layout.focus);
    }
}

fn confirm_tile_rects(app: &mut App, layout: &Layout, tiles: &Tiles) {
    let rects = layout
        .views()
        .into_iter()
        .zip(&tiles.slots)
        .map(|(view, rect)| {
            (
                view,
                layout::ViewRect {
                    x: i64::from(rect.x),
                    y: i64::from(rect.y),
                    width: i64::from(rect.width),
                    height: i64::from(rect.height),
                },
            )
        })
        .collect();
    app.pair.confirm_rects(layout, rects);
}

fn confirmed_views(layout: &Layout, companions: usize) -> Vec<DeskView> {
    let mut views = layout.views();
    views.truncate(1 + companions);
    views
}

fn close_requested_view(app: &mut App, view: DeskView) {
    if app.pair.mode == Mode::Solo || !requested_view(app, view) {
        return;
    }
    if app.pair.check_screens_before_edit {
        app.pair.queue_screen_edit(layout::Command::Close, view);
    } else {
        let setup = app.pair.active_setup().to_owned();
        app.apply_screen_edit(layout::Command::Close, view, &setup);
    }
}

fn apply_deferred_closes(
    app: &mut App,
    pending: Vec<DeferredClose>,
    confirmed: &Layout,
    mut window_is_live: impl FnMut(WindowId) -> bool,
) {
    for close in pending {
        if window_is_live(close.window) && confirmed.contains(close.view) {
            close_requested_view(app, close.view);
        }
    }
}

fn notice_input(app: &App, modal: bool, event: Event) -> Option<Event> {
    use ratatui::crossterm::event::{KeyCode, KeyModifiers};
    if event == Event::FocusLost {
        return Some(event);
    }
    let Event::Key(key) = event else {
        return None;
    };
    let expand = key.modifiers == KeyModifiers::CONTROL && key.code == KeyCode::Char('d');
    let permitted = if modal {
        expand || key.code == KeyCode::Esc
    } else {
        let alias = match key.code {
            KeyCode::Char('s' | 'S') => app.deck.shortcuts.find("Ctrl+Alt+S"),
            KeyCode::Char('e' | 'E') => app.deck.shortcuts.find("Ctrl+Alt+E"),
            _ => None,
        };
        expand
            || app.bars_apart && key.code == KeyCode::Esc
            || alias.is_none() && layout::Command::from_key(key).is_some()
            || key.modifiers == KeyModifiers::SUPER && matches!(key.code, KeyCode::Char('1'..='4'))
    };
    permitted.then_some(event)
}

fn same_placement(left: Option<&Layout>, right: Option<&Layout>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => left.trees() == right.trees() && left.focus == right.focus,
        (None, None) => true,
        _ => false,
    }
}

/// In focus mode, is this view on another screen than the one that fills its own?
fn apart(layout: &Layout, views: &[DeskView], full: Option<usize>, view: DeskView) -> bool {
    let wide = full.and_then(|slot| views.get(slot));
    wide.is_some_and(|&wide| layout.screen_of(wide) != layout.screen_of(view))
}

fn requested_view(app: &App, view: DeskView) -> bool {
    if app.pair.mode == Mode::Solo {
        app.desk_view == view
    } else {
        app.pair
            .saved
            .as_ref()
            .is_some_and(|layout| layout.contains(view))
    }
}

fn route_inactive_input(
    app: &mut App,
    view: DeskView,
    event: &WindowEvent,
    pointer: impl FnOnce(&mut App, &WindowEvent) -> bool,
) -> bool {
    if view == DeskView::Read && matches!(event, WindowEvent::PointerMove { .. }) {
        // The press carries only a cell. Keep the precise entry pixel for PDF hit testing.
        pointer(app, event);
        return false;
    }
    activate_view_from_input(app, view, event)
}

fn activate_view_from_input(app: &mut App, view: DeskView, event: &WindowEvent) -> bool {
    // A keyboard enter queued during mapping can arrive after IPC has already
    // focused the requested tile. Only writer input should change the saved focus.
    let activates = match event {
        WindowEvent::PointerButton { pressed: true, .. } => true,
        WindowEvent::Key { pressed: true, .. } => match wros_wayland::to_crossterm_event(event) {
            Some(Event::Key(key)) if crate::desk_layout_shortcut(app, key).is_some() => {
                // Desk controls start from the requested focus while Sway catches up.
                return requested_view(app, view);
            }
            Some(_) => true,
            None => false,
        },
        _ => false,
    };
    if !activates || !requested_view(app, view) {
        return false;
    }
    app.pair.cancel_openings_on_view_change(app.desk_view, view);
    app.activate_paired_view(view);
    if let Some(layout) = &mut app.pair.saved {
        layout.go_to(view);
        app.pair.pending = true;
    }
    true
}

fn draw_view(
    terminal: &mut Terminal,
    app: &mut App,
    (view, grip): (DeskView, Option<Orientation>),
    compact: bool,
    fullscreen: bool,
) -> io::Result<()> {
    let active = app.desk_view;
    let old_focus = app.focus_mode;
    let editor_focus = app.focus;
    let caret = app.caret;
    let modal = (view != active).then(|| std::mem::replace(&mut app.overlay, Overlay::None));
    app.desk_view = view;
    app.focus_mode = view.writes() && fullscreen;
    let layer = frame_pictures(terminal);
    let result = terminal.draw(|frame| {
        let mut images = layer.as_ref().map(|layer| layer.borrow_mut());
        crate::ui::draw_desk_tile(frame, app, images.as_deref_mut(), grip, compact, fullscreen);
    });
    app.desk_view = active;
    app.focus_mode = old_focus;
    if let Some(modal) = modal {
        app.overlay = modal;
        app.focus = editor_focus;
        app.caret = caret;
    }
    result.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Setup;
    use crate::display::sway::tests::{FakeTree, run_arrange};
    use grimoire_core::project::{self, Project};
    use std::io::{Read, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};
    use wros_wayland::{CellPos, WindowId, surface::SurfaceTable};

    #[test]
    fn desk_round4_close_waits_for_the_connected_setup() {
        let (_dir, mut app) = paired_app();
        let laptop = app.pair.saved.clone().unwrap();
        app.pair.check_screens_before_edit = true;
        let mut desk = desk_with_confirmed(laptop.clone());
        desk.close_slot(&mut app, 1, companion_window());
        assert_eq!(app.pair.saved.as_ref(), Some(&laptop));
        assert_eq!(app.pair.mode, Mode::Pair);
        assert_eq!(
            app.pair.edits_waiting_for_screens,
            [layout::PendingScreenEdit {
                command: layout::Command::Close,
                view: DeskView::Read,
                setup: layout::DEFAULT_SETUP.into(),
            }]
        );
        // Discovery confirmed the original setup. Close the captured companion.
        Desk::replay_screen_edits(&mut app);
        assert_eq!(app.pair.saved.as_ref().unwrap().views(), [DeskView::Write]);
        assert_eq!(app.pair.mode, Mode::Solo);
    }

    #[test]
    fn desk_round4_solo_result_on_a_new_setup_skips_the_laptop_confirmation() {
        let (_dir, mut app) = paired_app();
        let laptop = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, laptop.into());
        app.pair
            .command(layout::Command::OpenBeside(DeskView::Read), DeskView::Write);
        app.pair.command(layout::Command::Close, DeskView::Write);
        let (send, result) = mpsc::sync_channel(1);
        send.send(Ok(Some(Tiles {
            slots: vec![sway::Rect::default()],
            focus: 0,
            total: sway::Rect::default(),
            outputs: vec![("HDMI-1".into(), 1920, 1080)],
            on: "HDMI-1".into(),
        })))
        .unwrap();
        let mut desk = Desk {
            flight: Some(Flight {
                layout: app.pair.saved.clone(),
                mode: Mode::Solo,
                preview: false,
                project: app.project.root.clone(),
                setup: laptop.into(),
                solo_rollback: None,
                result,
            }),
            ..Desk::default()
        };
        assert!(desk.tick_state(&mut app).is_none());
        assert_eq!(app.pair.setup_key, "HDMI-1:1920x1080");
        assert!(app.pair.saved.is_none());
        // A stale confirmation here would have written the laptop survivor to disk.
        assert!(app.pair.use_project(&app.project.root, laptop.into()));
        assert!(app.pair.saved.is_none());
    }

    #[test]
    fn desk_round4_tiled_open_waits_for_the_connected_setup() {
        let (_dir, mut app) = paired_app();
        let laptop = app.pair.saved.clone().unwrap();
        app.pair.check_screens_before_edit = true;
        app.pair_command(layout::Command::OpenBelow(DeskView::Outline));
        assert_eq!(app.pair.saved.as_ref(), Some(&laptop));
        assert_eq!(
            app.pair.edits_waiting_for_screens,
            [layout::PendingScreenEdit {
                command: layout::Command::OpenBelow(DeskView::Outline),
                view: DeskView::Write,
                setup: layout::DEFAULT_SETUP.into(),
            }]
        );
        app.pair.setup_key = "HDMI-1:1920x1080".into();
        app.pair.saved = Some(Layout::pair(DeskView::Write, DeskView::Study));
        Desk::replay_screen_edits(&mut app);
        assert_eq!(
            app.pair.saved.as_ref().unwrap().views(),
            [DeskView::Write, DeskView::Outline, DeskView::Study]
        );
    }

    #[test]
    fn desk_round5_close_is_discarded_when_setup_changes() {
        let (_dir, mut app) = paired_app();
        app.pair.setup_key = "eDP-1:1280x800".into();
        app.pair.check_screens_before_edit = true;
        app.desk_view = DeskView::Read;
        app.pair_command(layout::Command::Close);
        // Discovery reports a different setup whose layout also contains Read.
        let dock = Layout::pair(DeskView::Read, DeskView::Outline);
        app.pair.setup_key = "HDMI-1:1920x1080".into();
        app.pair.saved = Some(dock.clone());
        Desk::replay_screen_edits(&mut app);
        assert_eq!(app.pair.saved.as_ref(), Some(&dock));
        assert_eq!(app.pair.mode, Mode::Pair);
        assert!(app.msg.contains("Try closing the view again"));
    }

    #[test]
    fn desk_round5_native_close_is_discarded_when_setup_changes() {
        let (_dir, mut app) = paired_app();
        app.pair.setup_key = "eDP-1:1280x800".into();
        app.pair.check_screens_before_edit = true;
        let mut desk = desk_with_confirmed(app.pair.saved.clone().unwrap());
        desk.close_slot(&mut app, 1, companion_window());
        assert_eq!(app.pair.edits_waiting_for_screens.len(), 1);

        let dock = Layout::pair(DeskView::Read, DeskView::Outline);
        app.pair.setup_key = "HDMI-1:1920x1080".into();
        app.pair.saved = Some(dock.clone());
        Desk::replay_screen_edits(&mut app);
        assert_eq!(app.pair.saved.as_ref(), Some(&dock));
        assert!(app.msg.contains("Try closing the view again"));
    }

    #[test]
    fn desk_round5_replayed_close_respects_open_modal() {
        let (_dir, mut app) = paired_app();
        let laptop = app.pair.saved.clone().unwrap();
        app.pair.setup_key = "eDP-1:1280x800".into();
        app.pair.check_screens_before_edit = true;
        app.desk_view = DeskView::Read;
        app.pair_command(layout::Command::Close);
        // A modal opens while screen discovery is pending.
        app.overlay = Overlay::Find {
            query: String::new(),
            with: None,
            on_with: false,
            from: (0, 0),
        };
        assert!(app.pair_modal());
        Desk::replay_screen_edits(&mut app);
        assert_eq!(app.pair.saved.as_ref(), Some(&laptop));
        assert_eq!(app.pair.mode, Mode::Pair);
        assert_eq!(app.desk_view, DeskView::Read);
        assert!(app.pair_modal());
    }

    #[test]
    fn desk_round5_absent_source_view_keeps_dock_layout() {
        let (_dir, mut app) = paired_app();
        app.pair.setup_key = "eDP-1:1280x800".into();
        app.pair.check_screens_before_edit = true;
        app.desk_view = DeskView::Read;
        app.pair_command(layout::Command::OpenBelow(DeskView::Outline));
        // Dock connects with a saved Write/Study layout (Read is absent).
        let dock = Layout::pair(DeskView::Write, DeskView::Study);
        app.pair.setup_key = "HDMI-1:1920x1080".into();
        app.pair.saved = Some(dock.clone());
        Desk::replay_screen_edits(&mut app);
        assert_eq!(app.pair.saved.as_ref(), Some(&dock));
        assert_eq!(app.pair.mode, Mode::Pair);
        assert!(app.msg.contains("Focus a view here"));
    }

    #[test]
    fn desk_round5_same_setup_open_uses_the_visible_solo_view() {
        let (_dir, mut app) = paired_app();
        app.pair.setup_key = "eDP-1:1280x800".into();
        app.pair.check_screens_before_edit = true;
        app.switch_desk_view(DeskView::Study);
        assert_eq!(app.pair.mode, Mode::Solo);
        app.pair_command(layout::Command::OpenBelow(DeskView::Outline));
        assert_eq!(app.pair.edits_waiting_for_screens.len(), 1);

        Desk::replay_screen_edits(&mut app);
        assert_eq!(
            app.pair.saved.as_ref().unwrap().views(),
            [DeskView::Study, DeskView::Outline]
        );
    }

    #[test]
    fn desk_round5_review_close_rechecks_connected_screens() {
        check_screens_after_review(("eDP-1", 1280, 800), ReviewRace::None);
    }

    #[test]
    fn desk_round5_review_close_restores_the_dock_if_still_connected() {
        check_screens_after_review(("HDMI-1", 1920, 1080), ReviewRace::None);
    }

    #[test]
    fn desk_round5_review_close_ignores_an_older_arrangement() {
        check_screens_after_review(("eDP-1", 1280, 800), ReviewRace::OldArrangement);
    }

    #[test]
    fn desk_round7_rediscovery_remembers_a_resize_on_the_original_setup() {
        check_screens_after_review(("eDP-1", 1280, 800), ReviewRace::AppliedResize);
    }

    #[test]
    fn desk_round7_rediscovery_does_not_save_a_resize_across_setups() {
        check_screens_after_review(("HDMI-1", 1920, 1080), ReviewRace::AppliedResize);
    }

    #[test]
    fn desk_round7_failed_review_rediscovery_retains_restore_intent() {
        check_screens_after_review(("HDMI-1", 1920, 1080), ReviewRace::FailedDiscovery);
    }

    #[test]
    fn desk_round7_exhausted_screen_retries_keep_the_restore_available() {
        let (_dir, mut app) = paired_app();
        let laptop = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, laptop.into());
        let mut desk = Desk {
            socket: Some(app.project.root.join("unused-sway.sock")),
            pending_setup: Some(PendingSetup::new(
                app.project.root.clone(),
                "HDMI-1:1920x1080".into(),
            )),
            ..Desk::default()
        };
        for failures in 1..=PendingSetup::MAX_ATTEMPTS {
            let (send, result) = mpsc::sync_channel(1);
            send.send(Err(io::Error::other("no reply"))).unwrap();
            desk.discovery = Some(Discovery {
                project: app.project.root.clone(),
                purpose: DiscoveryPurpose::Restore,
                result,
            });
            let exhausted = failures == PendingSetup::MAX_ATTEMPTS;
            assert_eq!(desk.restore_pending_setup(&mut app), exhausted);
            assert_eq!(desk.pending_setup.as_ref().unwrap().failures, failures);
            assert_eq!(desk.restore_pending_setup(&mut app), exhausted);
            assert!(!desk.checking_screens());
            assert_eq!(app.pair.setup_key, laptop);
        }
        assert!(app.msg.contains("Open or close a view"));
        app.pair
            .queue_screen_edit(layout::Command::OpenBeside(DeskView::Read), DeskView::Write);
        assert!(!desk.restore_pending_setup(&mut app));
        assert!(desk.checking_screens());
        assert_eq!(desk.pending_setup.as_ref().unwrap().failures, 0);
    }

    #[derive(Clone, Copy, PartialEq)]
    enum ReviewRace {
        None,
        OldArrangement,
        AppliedResize,
        FailedDiscovery,
    }

    fn check_screens_after_review(
        (name, width, height): (&'static str, u32, u32),
        race: ReviewRace,
    ) {
        let expected_setup = format!("{name}:{width}x{height}");
        let base = tempfile::tempdir().unwrap();
        let sock = base.path().join("sway-outputs.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let (reply, wait_for_reply) = mpsc::sync_channel(1);
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let (kind, _) = read_ipc(&mut stream).unwrap();
            assert_eq!(kind, GET_TREE);
            wait_for_reply.recv().unwrap();
            if race == ReviewRace::FailedDiscovery {
                drop(stream);
                stream = listener.accept().unwrap().0;
                assert_eq!(read_ipc(&mut stream).unwrap().0, GET_TREE);
            }
            let payload = format!(
                r#"{{"id":1,"type":"output","name":"{name}","layout":"splith","rect":{{"x":0,"y":0,"width":{width},"height":{height}}},"nodes":[]}}"#
            );
            write_ipc(&mut stream, GET_TREE, &payload).unwrap();
        });

        let (dir, mut app) = paired_app();
        let dock_setup = "HDMI-1:1920x1080";
        let dock = Layout::pair(DeskView::Write, DeskView::Study);
        app.pair.use_project(&app.project.root, dock_setup.into());
        app.pair.saved = Some(dock.clone());
        app.pair.confirmation().unwrap();
        app.pair
            .use_project(&app.project.root, "eDP-1:1280x800".into());
        let mut laptop = Layout::pair(DeskView::Write, DeskView::Read);
        app.pair.saved = Some(laptop.clone());
        app.pair.confirmation().unwrap();
        if race == ReviewRace::AppliedResize {
            // Sway applied the resize while a reader panel deferred the setup change.
            app.pair.drag(650);
            app.pair.pending = false;
            laptop = app.pair.saved.clone().unwrap();
        }
        let mut desk = Desk {
            socket: Some(sock),
            pending_setup: Some(PendingSetup {
                discarded_edit: race == ReviewRace::AppliedResize,
                ..PendingSetup::new(app.project.root.clone(), dock_setup.into())
            }),
            confirmed: Some(laptop.clone()),
            ..Desk::default()
        };
        let mut finish = None;
        if race == ReviewRace::OldArrangement {
            let (send, result) = mpsc::sync_channel(1);
            desk.flight = Some(Flight {
                layout: None,
                mode: Mode::Solo,
                preview: false,
                project: app.project.root.clone(),
                setup: app.pair.setup_key.clone(),
                solo_rollback: None,
                result,
            });
            finish = Some(send);
        }
        // Review just closed. Keep the laptop layout until Sway answers again.
        assert!(desk.tick_state(&mut app).is_none());
        assert_eq!(app.pair.setup_key, "eDP-1:1280x800");
        assert_eq!(app.pair.saved.as_ref(), Some(&laptop));
        if let Some(send) = finish {
            send.send(Ok(Some(Tiles {
                slots: vec![sway::Rect::default()],
                focus: 0,
                total: sway::Rect::default(),
                outputs: vec![("HDMI-1".into(), 1920, 1080)],
                on: "HDMI-1".into(),
            })))
            .unwrap();
        }
        assert!(desk.tick_state(&mut app).is_none());
        assert_eq!(app.pair.saved.as_ref(), Some(&laptop));
        reply.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while (desk.checking_screens() || desk.flight.is_some() || desk.pending_setup.is_some())
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
            desk.tick_state(&mut app);
        }
        assert!(!desk.checking_screens());
        assert!(desk.flight.is_none());
        assert!(desk.pending_setup.is_none());
        assert_eq!(app.pair.setup_key, expected_setup);
        let expected_layout = if expected_setup == dock_setup {
            dock
        } else {
            laptop
        };
        assert_eq!(app.pair.saved.as_ref(), Some(&expected_layout));
        if race == ReviewRace::AppliedResize {
            assert_eq!(
                app.msg.contains("Try the layout change again"),
                expected_setup == dock_setup
            );
            let mut reopened = layout::State::default();
            reopened.set_record_dir(dir.path().join("profile"));
            reopened.use_project(&app.project.root, "eDP-1:1280x800".into());
            let expected_ratio = if expected_setup == dock_setup {
                500
            } else {
                650
            };
            assert_eq!(
                reopened.saved.as_ref().unwrap().pair_ratio(),
                Some(expected_ratio)
            );
            reopened.use_project(&app.project.root, dock_setup.into());
            assert_eq!(
                reopened.saved,
                Some(Layout::pair(DeskView::Write, DeskView::Study))
            );
        }
        server.join().unwrap();
    }

    #[test]
    fn desk_round5_solo_rejects_tiled_primary() {
        let base = tempfile::tempdir().unwrap();
        let sock = base.path().join("sway-tiled.sock");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let server = spawn_sway_stuck_in_tiled_mode(&sock, commands.clone());
        let result = sway::arrange(
            &sock,
            Arrange::Solo {
                fullscreen: true,
                screen: None,
            },
        );
        server.join().unwrap();
        assert_eq!(*commands.lock().unwrap(), ["[con_id=10] fullscreen enable"]);
        assert!(
            result.is_err(),
            "expected Solo arrange to fail when fullscreen_mode stays 0"
        );
    }

    fn spawn_sway_stuck_in_tiled_mode(
        socket: &std::path::Path,
        commands: Arc<Mutex<Vec<String>>>,
    ) -> std::thread::JoinHandle<()> {
        let listener = UnixListener::bind(socket).unwrap();
        let pid = std::process::id();
        let tree = format!(
            r#"{{"id":1,"type":"output","name":"eDP-1","layout":"splith","rect":{{"x":0,"y":0,"width":1280,"height":800}},"nodes":[{{"id":10,"pid":{pid},"app_id":"wros.grimoire","focused":true,"fullscreen_mode":0,"rect":{{"x":0,"y":0,"width":1280,"height":800}},"nodes":[]}}]}}"#
        );
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            while let Ok((kind, payload)) = read_ipc(&mut stream) {
                match kind {
                    GET_TREE => write_ipc(&mut stream, GET_TREE, &tree).unwrap(),
                    RUN_COMMAND => {
                        commands.lock().unwrap().push(payload);
                        write_ipc(&mut stream, RUN_COMMAND, r#"[{"success":true}]"#).unwrap();
                    }
                    other => panic!("unexpected sway IPC message type {other}"),
                }
            }
        })
    }

    #[test]
    fn desk_round6_failed_solo_restores_last_confirmed_pair() {
        check_failed_solo_restores_confirmed(Mode::Pair);
    }

    #[test]
    fn desk_round6_failed_solo_restores_last_confirmed_fullscreen_view() {
        check_failed_solo_restores_confirmed(Mode::Focus);
    }

    #[test]
    fn desk_round7_failed_solo_restores_the_pair_even_after_closing_the_epub() {
        let (_dir, mut app) = paired_app();
        let setup = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, setup.into());
        let mut previous = Layout::pair(DeskView::Write, DeskView::Read);
        previous.book = Some("a".repeat(64));
        app.pair.saved = Some(previous.clone());
        app.pair.mode = Mode::Pair;
        app.pair.confirmation().unwrap();
        app.pair_command(layout::Command::Close);
        let requested = app.pair.saved.clone().unwrap();
        assert_eq!(requested.views(), [DeskView::Read]);
        // Esc cleared only the remembered book while the fullscreen request ran.
        app.pair.remember_book(None);
        let (send, result) = mpsc::sync_channel(1);
        send.send(Err(io::Error::other("still tiled"))).unwrap();
        let mut desk = Desk {
            flight: Some(Flight {
                layout: Some(requested),
                mode: Mode::Solo,
                preview: false,
                project: app.project.root.clone(),
                setup: setup.into(),
                solo_rollback: Some((previous.clone(), Mode::Pair)),
                result,
            }),
            ..Desk::default()
        };

        assert!(desk.tick_state(&mut app).is_none());
        assert_eq!(app.pair.mode, Mode::Pair);
        previous.book = None;
        assert_eq!(app.pair.saved.as_ref(), Some(&previous));
    }

    #[test]
    fn desk_round7_confirmed_solo_remembers_a_new_book_without_rearranging() {
        let (dir, mut app) = paired_app();
        let setup = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, setup.into());
        let mut previous = Layout::pair(DeskView::Write, DeskView::Read);
        previous.book = Some("a".repeat(64));
        app.pair.saved = Some(previous.clone());
        app.pair.mode = Mode::Pair;
        app.pair.confirmation().unwrap();
        let mut desk = desk_with_confirmed(previous);
        let socket = dir.path().join("sway-solo.sock");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let server = spawn_solo_sway(&socket, commands.clone(), 2);
        desk.socket = Some(socket);
        app.pair_command(layout::Command::Close);
        assert!(desk.tick_state(&mut app).is_none());
        wait_for_solo_flight(&mut desk, &mut app);
        assert_eq!(app.pair.mode, Mode::Solo);
        assert_eq!(app.desk_view, DeskView::Read);

        let next = "b".repeat(64);
        app.pair.remember_book(Some(next.clone()));
        desk.tick_state(&mut app);
        let deadline = Instant::now() + Duration::from_secs(2);
        while desk.flight.is_some() || desk.checking_screens() {
            assert!(Instant::now() < deadline);
            desk.tick_state(&mut app);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*commands.lock().unwrap(), ["[con_id=10] fullscreen enable"]);
        let mut reopened = layout::State::default();
        reopened.set_record_dir(dir.path().join("profile"));
        reopened.use_project(&app.project.root, setup.into());
        assert_eq!(reopened.saved.unwrap().book, Some(next));
        server.join().unwrap();
    }

    #[test]
    fn desk_round6_confirmed_solo_close_persists_the_survivor() {
        let (dir, mut app) = paired_app();
        let setup = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, setup.into());
        let previous = Layout::pair(DeskView::Read, DeskView::Write);
        app.pair.saved = Some(previous.clone());
        app.pair.mode = Mode::Pair;
        app.activate_paired_view(DeskView::Read);
        app.pair.confirmation().unwrap();
        let mut desk = desk_with_confirmed(previous);
        let sock = dir.path().join("sway-solo.sock");
        let server = spawn_solo_sway(&sock, Arc::new(Mutex::new(Vec::new())), 1);
        desk.socket = Some(sock);
        app.pair_command(layout::Command::Close);
        assert!(desk.tick_state(&mut app).is_none());
        wait_for_solo_flight(&mut desk, &mut app);
        server.join().unwrap();
        assert_eq!(app.pair.mode, Mode::Solo);
        assert!(!app.pair.pending);
        assert!(desk.confirmed.is_none());
        let mut reopened = layout::State::default();
        reopened.set_record_dir(dir.path().join("profile"));
        reopened.use_project(&app.project.root, setup.into());
        assert_eq!(reopened.saved.unwrap().views(), [DeskView::Write]);
    }

    fn check_failed_solo_restores_confirmed(mode: Mode) {
        let (dir, mut app) = paired_app();
        let setup = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, setup.into());
        let previous = Layout::pair(DeskView::Read, DeskView::Write);
        app.pair.saved = Some(previous.clone());
        app.pair.mode = mode;
        app.activate_paired_view(DeskView::Read);
        app.pair.confirmation().unwrap();
        let mut desk = desk_with_confirmed(previous.clone());
        desk.full = (mode == Mode::Focus).then(|| previous.focus_slot());
        let sock = dir.path().join("sway-tiled.sock");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let server = spawn_sway_stuck_in_tiled_mode(&sock, commands.clone());
        desk.socket = Some(sock);
        app.pair_command(layout::Command::Close);
        assert_eq!(app.pair.mode, Mode::Solo);
        assert_eq!(app.pair.saved.as_ref().unwrap().views(), [DeskView::Write]);
        assert!(desk.tick_state(&mut app).is_none());
        // The old surfaces and their input mapping are already gone.
        assert!(desk.confirmed.is_none());
        assert!(desk.full.is_none());
        server.join().unwrap();
        wait_for_solo_flight(&mut desk, &mut app);
        assert_eq!(*commands.lock().unwrap(), ["[con_id=10] fullscreen enable"]);
        assert_eq!(app.pair.mode, mode);
        assert_eq!(app.pair.saved.as_ref(), Some(&previous));
        assert!(app.pair.pending);
        let target = desk.tick_state(&mut app).unwrap();
        let fullscreen = (mode == Mode::Focus).then(|| target.focus_slot());
        let (result, _, tree) = run_arrange(
            FakeTree::new(1280, 800),
            Arrange::Layout(target, fullscreen),
        );
        assert_eq!(result.unwrap().unwrap().slots.len(), 2);
        assert_eq!(tree.focused_id(), Some(101));
    }

    fn wait_for_solo_flight(desk: &mut Desk, app: &mut App) {
        assert!(desk.flight.is_some());
        let deadline = Instant::now() + Duration::from_secs(2);
        while desk.flight.is_some() {
            assert!(Instant::now() < deadline);
            desk.tick_state(app);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn desk_round4_opening_a_surface_keeps_the_confirmed_slots_visible() {
        let pair = Layout::pair(DeskView::Write, DeskView::Read);
        assert_eq!(confirmed_views(&pair, 2), [DeskView::Write, DeskView::Read]);
        assert_eq!(confirmed_views(&pair, 0), [DeskView::Write]);
    }

    fn paired_app() -> (tempfile::TempDir, App) {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::with(
            Project::load(dir.path()).unwrap(),
            Setup {
                music: Default::default(),
                theme: crate::theme::default_theme(),
                settings: Default::default(),
                background: false,
            },
        )
        .unwrap();
        app.commonplace
            .set_paths(dir.path().join("library"), dir.path().join("cache"));
        app.commonplace
            .set_epub_data_dir(dir.path().join("profile"));
        app.pair.set_record_dir(dir.path().join("profile"));
        app.pair.available = true;
        app.pair
            .command(layout::Command::PairWith(DeskView::Read), DeskView::Write);
        (dir, app)
    }

    #[test]
    fn desk_round8_commonplace_restore_uses_the_fixture() {
        let (dir, mut app) = paired_app();
        let library = dir.path().join("library");
        assert_eq!(app.commonplace.commonplace_path(), library);
        let study = Layout::pair(DeskView::Write, DeskView::Study);
        restore_saved_layout(&mut app, &study);
        assert!(library.join("store").is_dir());
    }

    #[test]
    fn r14_pointer_keeps_each_offset_through_the_last_move() {
        if !crate::ui_tests::shelf_home_exact(
            "display::desk::tests::r14_pointer_keeps_each_offset_through_the_last_move",
        ) {
            return;
        }
        let (_dir, mut app) = paired_app();
        let (_, _, [mut primary, _], _wire) = crate::display::bars::two_screens();
        let window = wayland(&primary).unwrap().id;
        let mut desk = Desk::default();
        let movement = |n| {
            InputEvent::Wayland(WindowEvent::PointerMove {
                window,
                cell: CellPos { column: 4, row: 1 },
                pixel: (32 + n, 16 + n),
            })
        };
        let mut moves = std::collections::VecDeque::from([movement(3), movement(7)]);
        app.page_view.in_cell = Some((1, 1));
        let mut offsets = Vec::new();
        let last = crate::settle_moves(
            &mut moves,
            &mut app,
            movement(1),
            |queue| !queue.is_empty(),
            std::collections::VecDeque::pop_front,
            |_, app, ev| {
                desk.input(&mut primary, app, ev);
                offsets.push(app.page_view.in_cell.unwrap());
            },
        );
        desk.input(&mut primary, &mut app, last.unwrap());
        offsets.push(app.page_view.in_cell.unwrap());
        assert_eq!(offsets, [(1, 1), (3, 3), (7, 7)]);
    }

    #[test]
    fn rc36_cr249_045_inactive_read_updates_pixel_before_click() {
        let (_dir, mut app) = paired_app();
        app.desk_view = DeskView::Write;
        let window = companion_window();
        let cell = CellPos { column: 4, row: 1 };
        let movement = WindowEvent::PointerMove {
            window,
            cell,
            pixel: (72, 16),
        };
        let mut pixel = (-1, -1);
        assert!(!route_inactive_input(
            &mut app,
            DeskView::Read,
            &movement,
            |_, event| {
                if let WindowEvent::PointerMove { pixel: next, .. } = event {
                    pixel = *next;
                }
                false
            }
        ));
        assert_eq!(app.desk_view, DeskView::Write);
        let click = WindowEvent::PointerButton {
            window,
            cell,
            button: PointerButton::Left,
            pressed: true,
        };
        assert!(route_inactive_input(
            &mut app,
            DeskView::Read,
            &click,
            |_, _| panic!("press delivered before activation")
        ));
        assert_eq!(app.desk_view, DeskView::Read);
        assert_eq!(pixel, (72, 16));
    }

    #[test]
    fn rc36_cr242_015_closed_book_stays_closed_in_rollback() {
        let (_dir, mut app) = paired_app();
        let mut desk = Desk {
            confirmed: app.pair.saved.clone(),
            ..Desk::default()
        };
        app.pair.remember_book(Some("a".repeat(64)));
        desk.remember_arrangement(&mut app, false);
        assert_eq!(desk.confirmed, app.pair.saved);
        app.pair.remember_book(None);
        desk.remember_arrangement(&mut app, false);
        assert_eq!(desk.confirmed, app.pair.saved);
    }

    #[test]
    fn rc36_cr242_013_retry_clears_only_its_own_notice() {
        for newer in [false, true] {
            let (dir, mut app) = paired_app();
            let mut desk = Desk::default();
            let records = dir.path().join("profile/desk-layouts");
            std::fs::create_dir_all(records.parent().unwrap()).unwrap();
            std::fs::write(&records, "").unwrap();
            app.pair.remember_book(Some("a".repeat(64)));
            desk.remember_arrangement(&mut app, false);
            assert!(app.msg.contains("Could not remember this arrangement"));
            assert!(desk.book_retry_at.is_some());
            std::fs::remove_file(records).unwrap();
            if newer {
                app.msg = "Draft saved".into();
            }
            desk.remember_arrangement(&mut app, false);
            assert_eq!(app.msg, if newer { "Draft saved" } else { "" });
        }
    }

    #[test]
    fn rc36_cr214_050_tab_stays_in_fullscreen_write() {
        use crate::app::{Focus, Key};
        let dir = tempfile::tempdir().unwrap();
        let scene = dir.path().join("manuscript/01-Chapter-One/01-Scene.md");
        std::fs::create_dir_all(scene.parent().unwrap()).unwrap();
        std::fs::write(scene, "draft").unwrap();
        let mut app = App::with(
            Project::load(dir.path()).unwrap(),
            Setup {
                music: Default::default(),
                theme: crate::theme::default_theme(),
                settings: Default::default(),
                background: false,
            },
        )
        .unwrap();
        app.deck.state.current_mut().outline = true;
        app.desk_view = DeskView::Write;
        app.pair.mode = Mode::Focus;
        app.focus_mode = false;
        app.focus = Focus::Editor;
        assert!(app.open.is_some());
        app.cycle_focus(true);
        assert_eq!(app.focus, Focus::Editor);
        app.on_editor_key(Key::Char('Z'));
        assert!(app.editor.text().contains('Z'));
        app.pair.mode = Mode::Pair;
        app.cycle_focus(false);
        assert_eq!(app.focus, Focus::Tree);
    }

    #[test]
    fn desk_round8_failed_book_save_stays_pending_without_rearranging() {
        let (dir, mut app) = paired_app();
        let setup = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, setup.into());
        let read = Layout {
            root: Node::leaf(DeskView::Read),
            focus: DeskView::Read,
            book: Some("a".repeat(64)),
            screens: Default::default(),
        };
        app.pair.saved = Some(read);
        app.activate_paired_view(DeskView::Read);
        app.pair.confirmation().unwrap();
        let records = dir.path().join("profile/desk-layouts");
        let parked = records.with_extension("parked");
        std::fs::rename(&records, &parked).unwrap();
        std::fs::write(&records, "").unwrap();

        let book = "b".repeat(64);
        app.pair.remember_book(Some(book.clone()));
        let mut desk = Desk {
            confirmed_solo: Some(DeskView::Read),
            ..Desk::default()
        };
        feed_book_discovery(&mut desk, &app, setup);
        assert!(desk.tick_state(&mut app).is_none());
        assert!(app.msg.contains("Could not remember this arrangement"));
        assert!(app.pair.book_save_pending);
        assert!(!app.pair.pending);
        assert!(desk.flight.is_none());

        std::fs::remove_file(&records).unwrap();
        std::fs::rename(&parked, &records).unwrap();
        let socket = dir.path().join("unused-sway.sock");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let server = spawn_solo_sway(&socket, commands.clone(), 1);
        desk.socket = Some(socket);
        desk.tick_state(&mut app);
        assert!(!desk.checking_screens(), "the retry must wait");
        assert!(desk.flight.is_none());

        desk.book_retry_at = Some(Instant::now());
        desk.tick_state(&mut app);
        assert!(desk.checking_screens());
        let deadline = Instant::now() + Duration::from_secs(2);
        while desk.checking_screens() {
            assert!(Instant::now() < deadline);
            desk.tick_state(&mut app);
            std::thread::sleep(Duration::from_millis(5));
        }
        server.join().unwrap();
        assert!(commands.lock().unwrap().is_empty());
        assert!(!app.pair.book_save_pending);
        assert!(desk.flight.is_none());
        let mut reopened = layout::State::default();
        reopened.set_record_dir(dir.path().join("profile"));
        reopened.use_project(&app.project.root, setup.into());
        assert_eq!(reopened.saved.unwrap().book, Some(book));
    }

    fn feed_book_discovery(desk: &mut Desk, app: &App, setup: &str) {
        feed_discovery(desk, app, DiscoveryPurpose::Book, setup, "");
    }

    #[test]
    fn r4_box_hotplug_during_an_arrangement_waits_for_discovery() {
        let (_dir, mut app) = paired_app();
        let old = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, old.into());
        let (reply, result) = mpsc::sync_channel(1);
        reply.send(Ok(None)).unwrap();
        let mut desk = Desk {
            flight: Some(Flight {
                layout: None,
                mode: Mode::Solo,
                preview: false,
                project: app.project.root.clone(),
                setup: old.into(),
                solo_rollback: None,
                result,
            }),
            screens_changed: true,
            ..Desk::default()
        };
        feed_discovery(&mut desk, &app, DiscoveryPurpose::Project, old, "eDP-1");
        desk.tick_state(&mut app);
        assert!(
            desk.screens_changed,
            "the older discovery cannot consume the new event"
        );
    }

    fn feed_discovery(
        desk: &mut Desk,
        app: &App,
        purpose: DiscoveryPurpose,
        setup: &str,
        on: &str,
    ) {
        let (send, result) = mpsc::sync_channel(1);
        let (setup, on) = (setup.into(), on.into());
        send.send(Ok(Found { setup, on })).unwrap();
        desk.discovery = Some(Discovery {
            project: app.project.root.clone(),
            purpose,
            result,
        });
    }

    fn r5_solo_app() -> (tempfile::TempDir, App) {
        let (dir, mut app) = paired_app();
        app.pair.use_project(&app.project.root, TWO_SCREENS.into());
        assert_eq!(app.pair.mode, Mode::Solo);
        assert!(!app.pair.pending);
        (dir, app)
    }

    fn fail_solo_room_request(desk: &mut Desk, app: &App, project: PathBuf) {
        let (send, result) = mpsc::sync_channel(1);
        send.send(Err(io::Error::other("lost the reply"))).unwrap();
        desk.asked_full = Some(false);
        desk.flight = Some(Flight {
            layout: None,
            mode: Mode::Solo,
            preview: false,
            project,
            setup: app.pair.setup_key.clone(),
            solo_rollback: None,
            result,
        });
    }

    #[test]
    fn r5_a_late_room_failure_does_not_count_as_the_new_desks_request() {
        let (dir, mut app) = r5_solo_app();
        let mut desk = Desk::default();
        fail_solo_room_request(&mut desk, &app, dir.path().join("previous"));
        desk.tick_state(&mut app);
        assert!(desk.asked_full.is_none());
    }

    #[test]
    fn r5_a_solo_room_request_has_a_second_chance() {
        let (dir, mut app) = r5_solo_app();
        let mut desk = Desk {
            socket: Some(dir.path().join("unused-sway.sock")),
            ..Desk::default()
        };
        fail_solo_room_request(&mut desk, &app, app.project.root.clone());
        desk.tick_state(&mut app);
        let retry = desk.flight.take().expect("the room is requested again");
        assert_eq!(retry.project, app.project.root);

        fail_solo_room_request(&mut desk, &app, app.project.root.clone());
        desk.tick_state(&mut app);
        assert!(desk.flight.is_none(), "the retry is bounded");
    }

    #[test]
    fn r5_a_failed_hotplug_check_reports_the_error() {
        let (dir, mut app) = r5_solo_app();
        let mut desk = Desk {
            socket: Some(dir.path().join("unused-sway.sock")),
            screens_changed: true,
            ..Desk::default()
        };
        desk.tick_state(&mut app);
        let (send, result) = mpsc::sync_channel(1);
        send.send(Err(io::Error::other("lost the reply"))).unwrap();
        desk.discovery.as_mut().unwrap().result = result;
        assert!(desk.poll_discovery(&mut app));
        assert!(app.msg.contains("Could not check the connected screens"));
        assert_eq!(app.pair.setup_key, TWO_SCREENS);
    }

    #[test]
    fn r5_unplugging_the_keyboard_screen_in_solo_refocuses_the_view() {
        let (dir, mut app) = r5_solo_app();
        app.pair.on = "HDMI-A-1".into();
        let mut desk = Desk {
            socket: Some(dir.path().join("unused-sway.sock")),
            on: app.pair.on.clone(),
            asked_full: Some(true),
            ..Desk::default()
        };
        feed_discovery(
            &mut desk,
            &app,
            DiscoveryPurpose::Project,
            "eDP-1:1280x800",
            "eDP-1",
        );
        desk.tick_state(&mut app);
        assert_eq!(desk.on, "eDP-1");
        assert_eq!(app.pair.on, "eDP-1");
        assert_eq!(desk.flight.as_ref().expect("refocus solo").mode, Mode::Solo);
    }

    const TWO_SCREENS: &str = "HDMI-A-1:1920x1080+eDP-1:1280x800";

    /// Pressed right after signing in, before sway has said which screens there are.
    #[test]
    fn a_view_sent_to_the_next_screen_waits_until_the_screens_are_known() {
        let (_dir, mut app) = paired_app();
        app.pair.saved = None;
        app.pair.mode = Mode::Solo;
        app.pair.check_screens_before_edit = true;
        assert!(app.pair.setup_key.is_empty() && app.pair.on.is_empty());
        app.pair_command(layout::Command::ToScreen);
        assert_eq!(app.pair.edits_waiting_for_screens.len(), 1, "{}", app.msg);

        let mut desk = Desk::default();
        feed_discovery(
            &mut desk,
            &app,
            DiscoveryPurpose::Project,
            TWO_SCREENS,
            "HDMI-A-1",
        );
        assert!(desk.poll_discovery(&mut app));
        let layout = app.pair.saved.as_ref().expect("it went somewhere");
        assert_eq!(layout.screen_of(DeskView::Write), Some("eDP-1"));
        assert!(app.pair.pending);
        assert!(app.msg.is_empty(), "{}", app.msg);
    }

    /// An answer that is older than the last arrangement doesn't take its place.
    #[test]
    fn an_arrangement_knows_the_screen_better_than_an_earlier_look() {
        let (_dir, mut app) = paired_app();
        app.pair.use_project(&app.project.root, TWO_SCREENS.into());
        app.pair.on = "eDP-1".into();
        let mut desk = Desk::default();
        let purpose = DiscoveryPurpose::Project;
        feed_discovery(&mut desk, &app, purpose, TWO_SCREENS, "HDMI-A-1");
        assert!(desk.poll_discovery(&mut app));
        assert_eq!(app.pair.on, "eDP-1");
        // Unless that screen is gone.
        feed_discovery(&mut desk, &app, purpose, "DP-2:1920x1080", "DP-2");
        assert!(desk.poll_discovery(&mut app));
        assert_eq!(app.pair.on, "DP-2");
    }

    #[test]
    fn box_focus_leaves_the_other_screen_between_bars() {
        let (_dir, mut app) = paired_app();
        app.pair.setup_key = TWO_SCREENS.into();
        app.pair.on = "eDP-1".into();
        app.pair.command(layout::Command::ToScreen, DeskView::Read);
        assert!(app.pair.saved.as_ref().unwrap().on_two_screens());
        let (send, result) = mpsc::sync_channel(1);
        send.send(Ok(None)).unwrap();
        let mut desk = Desk {
            asked_full: Some(true),
            flight: Some(Flight {
                layout: app.pair.saved.clone(),
                mode: Mode::Focus,
                preview: false,
                project: app.project.root.clone(),
                setup: TWO_SCREENS.into(),
                solo_rollback: None,
                result,
            }),
            ..Desk::default()
        };
        desk.tick_state(&mut app);
        assert!(desk.between_bars);
    }

    /// Where the first menu's title is on the bar.
    fn a_menus_title(app: &App) -> ratatui::layout::Rect {
        let mut bar = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 1)).unwrap();
        bar.draw(|f| crate::ui::draw_top_bar(f, app)).unwrap();
        let hits = app.bar_hits.borrow();
        let title = |hit: &crate::app::overlays::BarHit| {
            matches!(hit, crate::app::overlays::BarHit::Title(_))
        };
        hits.iter().find(|(_, hit)| title(hit)).unwrap().0
    }

    /// One view over the whole screen, and a second screen with nothing on it.
    #[test]
    fn the_other_screens_bars_work_while_one_view_is_in_focus() {
        const SETUP: &str = "a:960x640+b:960x640";
        let (_dir, mut app) = r5_solo_app();
        app.pair.use_project(&app.project.root, SETUP.into());
        app.desk_view = DeskView::Write;
        app.focus_mode = true;
        let (bars, top, [mut primary, _], _wire) = crate::display::bars::two_screens();
        let whole = sway::Rect {
            x: 0,
            y: 0,
            width: 960,
            height: 640,
        };
        let (send, result) = mpsc::sync_channel(1);
        send.send(Ok(Some(Tiles {
            slots: vec![whole],
            focus: 0,
            total: whole,
            outputs: vec![("a".into(), 960, 640), ("b".into(), 960, 640)],
            on: "a".into(),
        })))
        .unwrap();
        let mut desk = Desk {
            bars,
            asked_full: Some(true),
            flight: Some(Flight {
                layout: None,
                mode: Mode::Solo,
                preview: false,
                project: app.project.root.clone(),
                setup: app.pair.setup_key.clone(),
                solo_rollback: None,
                result,
            }),
            ..Desk::default()
        };
        desk.tick_state(&mut app);
        let title = a_menus_title(&app);
        desk.draw(&mut primary, &mut app);
        let click = WindowEvent::PointerButton {
            window: top,
            cell: CellPos {
                column: title.x,
                row: title.y,
            },
            button: PointerButton::Left,
            pressed: true,
        };
        desk.input(&mut primary, &mut app, InputEvent::Wayland(click));
        assert!(app.overlay.is_menu(), "the click did nothing");
    }

    /// In Focus, the view on the other screen stands between that screen's bars.
    /// The pointer has to meet it as it was drawn.
    #[test]
    fn the_pointer_meets_the_view_on_the_other_screen_as_it_was_drawn() {
        let (_dir, mut app) = paired_app();
        app.pair.setup_key = TWO_SCREENS.into();
        app.pair.on = "eDP-1".into();
        app.pair.command(layout::Command::ToScreen, DeskView::Read);
        let layout = app.pair.saved.clone().unwrap();
        assert!(layout.on_two_screens());
        assert_eq!(layout.views(), [DeskView::Read, DeskView::Write]);
        app.pair.mode = Mode::Focus;
        app.desk_view = DeskView::Read;
        let (bars, _, [mut primary, companion], _wire) = crate::display::bars::two_screens();
        let mut desk = Desk {
            bars,
            between_bars: true,
            full: Some(0),
            confirmed: Some(layout),
            companions: vec![companion],
            ..Desk::default()
        };
        let title = a_menus_title(&app);
        desk.draw(&mut primary, &mut app);
        let write = wayland(&desk.companions[0]).unwrap().id;
        let height = app.edit_height;
        let scroll = WindowEvent::PointerScroll {
            window: write,
            cell: CellPos { column: 9, row: 9 },
            vertical: 1,
            horizontal: 0,
        };
        desk.input(&mut primary, &mut app, InputEvent::Wayland(scroll));
        assert_eq!(app.edit_height, height);
        // Its first line is its own. The menus are on the bar above it.
        let click = WindowEvent::PointerButton {
            window: write,
            cell: CellPos {
                column: title.x,
                row: title.y,
            },
            button: PointerButton::Left,
            pressed: true,
        };
        let click = desk.input(&mut primary, &mut app, InputEvent::Wayland(click));
        assert!(matches!(click, Some(Event::Mouse(_))));
        app.on_click(title.x, title.y);
        assert!(!app.overlay.is_menu());
    }

    #[test]
    fn a_click_on_the_other_screen_keeps_an_arrangement_that_can_be_loaded() {
        let (_dir, mut app) = paired_app();
        app.pair.setup_key = TWO_SCREENS.into();
        app.pair.on = "eDP-1".into();
        app.pair.command(layout::Command::ToScreen, DeskView::Read);
        let before = app.pair.saved.clone().unwrap();
        assert!(before.on_two_screens() && before.valid());
        app.desk_view = DeskView::Read;
        let click = WindowEvent::PointerButton {
            window: companion_window(),
            cell: CellPos { column: 1, row: 1 },
            button: PointerButton::Left,
            pressed: true,
        };
        assert!(activate_view_from_input(&mut app, DeskView::Write, &click));
        let after = app.pair.saved.as_ref().unwrap();
        assert_eq!(after.focus, DeskView::Write);
        assert_eq!(after.trees(), before.trees(), "nothing moved");
        assert!(after.valid());
    }

    #[test]
    fn desk_round8_discarded_equalise_explains_how_to_retry() {
        let (dir, mut app) = paired_app();
        let laptop = "eDP-1:1280x800";
        let dock = "HDMI-1:1920x1080";
        let mut layout = Layout::pair(DeskView::Write, DeskView::Read);
        app.pair.use_project(&app.project.root, dock.into());
        layout.set_root_ratio(700);
        app.pair.saved = Some(layout.clone());
        app.pair.confirmation().unwrap();
        app.pair.use_project(&app.project.root, laptop.into());
        layout.set_root_ratio(600);
        app.pair.saved = Some(layout.clone());
        app.pair.mode = Mode::Pair;
        app.pair.confirmation().unwrap();
        let mut desk = desk_with_confirmed(layout);
        app.pair_command(layout::Command::Equalise);
        let (_send, result) = mpsc::sync_channel(1);
        let flight = Flight {
            layout: app.pair.saved.clone(),
            mode: Mode::Pair,
            preview: false,
            project: app.project.root.clone(),
            setup: laptop.into(),
            solo_rollback: None,
            result,
        };
        assert!(
            desk.load_observed_setup(&mut app, &flight, dock.into())
                .unwrap()
        );
        assert!(app.msg.contains("Try the layout change again"));
        assert_eq!(app.pair.saved.as_ref().unwrap().pair_ratio(), Some(700));
        let mut reopened = layout::State::default();
        reopened.set_record_dir(dir.path().join("profile"));
        reopened.use_project(&app.project.root, laptop.into());
        assert_eq!(reopened.saved.as_ref().unwrap().pair_ratio(), Some(600));
        reopened.use_project(&app.project.root, dock.into());
        assert_eq!(reopened.saved.unwrap().pair_ratio(), Some(700));
    }

    #[test]
    fn desk_round8_rapid_focus_cycles_use_the_requested_view() {
        let (_dir, mut app) = paired_app();
        app.pair.command(
            layout::Command::OpenBeside(DeskView::Outline),
            DeskView::Read,
        );
        app.pair.saved.as_mut().unwrap().focus = DeskView::Write;
        let confirmed = app.pair.saved.clone().unwrap();
        let window = companion_window();
        let tab = WindowEvent::Key {
            window,
            keysym: 0xff09,
            text: None,
            modifiers: wros_wayland::Modifiers {
                ctrl: true,
                alt: true,
                ..Default::default()
            },
            pressed: true,
        };
        let Event::Key(key) = wros_wayland::to_crossterm_event(&tab).unwrap() else {
            panic!("Tab did not translate to a key");
        };
        for next in [DeskView::Read, DeskView::Outline] {
            // Both key presses can still come from Write while Sway catches up.
            assert!(activate_view_from_input(&mut app, confirmed.focus, &tab));
            crate::route_key(&mut app, key, &mut false);
            assert_eq!(app.desk_view, next);
            assert_eq!(app.pair.saved.as_ref().unwrap().focus, next);
        }
    }

    #[test]
    fn desk_round8_close_blank_window_targets_the_opening_view() {
        let (_dir, mut app) = paired_app();
        let mut desk = desk_with_confirmed(app.pair.saved.clone().unwrap());
        app.pair_command(layout::Command::OpenBeside(DeskView::Outline));
        let opening = app.pair.saved.clone().unwrap();
        assert_eq!(
            opening.views(),
            [DeskView::Write, DeskView::Outline, DeskView::Read]
        );
        let window = test_window(&mut SurfaceTable::new(), 2);
        desk.bind_opening(&opening, 2, window);
        desk.close_slot(&mut app, 2, window);
        apply_deferred_closes(&mut app, desk.deferred_closes, &opening, |id| id == window);
        assert_eq!(
            app.pair.saved.as_ref().unwrap().views(),
            [DeskView::Write, DeskView::Read]
        );
    }

    #[test]
    fn desk_round8_failed_study_restore_keeps_the_active_view() {
        let (dir, mut app) = paired_app();
        let blocked = dir.path().join("blocked");
        std::fs::write(&blocked, "").unwrap();
        app.commonplace.set_paths(blocked, dir.path().join("cache"));
        let study = Layout {
            root: Node::leaf(DeskView::Study),
            focus: DeskView::Study,
            book: None,
            screens: Default::default(),
        };
        restore_saved_layout(&mut app, &study);
        assert!(app.msg.contains(layout::UNAVAILABLE));
        assert_eq!(app.desk_view, DeskView::Write);
    }

    fn companion_window() -> WindowId {
        test_window(&mut SurfaceTable::new(), 1)
    }

    fn test_window(table: &mut SurfaceTable, slot: usize) -> WindowId {
        table
            .open_window(
                WindowConfig::new(sway::VIEW_IDS[slot], "Grimoire"),
                PixelSize {
                    width: 640,
                    height: 400,
                },
            )
            .unwrap()
    }

    fn confirm_layout(app: &mut App, tree: FakeTree) -> (Vec<String>, FakeTree) {
        assert!(app.pair.pending);
        let layout = app.pair.saved.clone().unwrap();
        let (result, commands, tree) = run_arrange(tree, Arrange::Layout(layout.clone(), None));
        assert_eq!(result.unwrap().unwrap().focus, layout.focus_slot());
        app.activate_paired_view(layout.focus);
        app.pair.pending = false;
        (commands, tree)
    }

    fn desk_with_confirmed(layout: Layout) -> Desk {
        Desk {
            confirmed: Some(layout),
            ..Desk::default()
        }
    }

    fn drag_on(basis: Layout) -> Drag {
        Drag {
            basis,
            orientation: Orientation::Horizontal,
            total: 1200,
            ratio: Some(600),
            verified: 500,
        }
    }

    #[test]
    fn desk_round3_directional_focus_uses_the_adjacent_confirmed_tile() {
        let (_dir, mut app) = paired_app();
        let Node::Container { shares, .. } = &mut app.pair.saved.as_mut().unwrap().root else {
            unreachable!();
        };
        *shares = vec![1, 999];
        app.pair.command(
            layout::Command::OpenBelow(DeskView::Outline),
            DeskView::Write,
        );
        app.pair.command(
            layout::Command::Split(Orientation::Horizontal),
            DeskView::Write,
        );
        let requested = app.pair.saved.as_mut().unwrap();
        requested.focus = DeskView::Read;
        let (result, _, _) = run_arrange(
            FakeTree::with_count(1280, 800, 3),
            Arrange::Layout(requested.clone(), None),
        );
        let mut tiles = result.unwrap().unwrap();
        assert_eq!(
            tiles.slots.iter().map(|r| r.width).collect::<Vec<_>>(),
            [100, 100, 1080]
        );
        let requested = requested.clone();
        for slot in &mut tiles.slots {
            slot.x -= 1280; // This monitor is left of the desktop origin.
        }
        confirm_tile_rects(&mut app, &requested, &tiles);
        app.pair.command(
            layout::Command::FocusDirection(layout::Direction::Left),
            DeskView::Read,
        );
        assert_eq!(app.pair.saved.as_ref().unwrap().focus, DeskView::Outline);
        app.pair.command(
            layout::Command::FocusDirection(layout::Direction::Left),
            DeskView::Outline,
        );
        assert_eq!(app.pair.saved.as_ref().unwrap().focus, DeskView::Write);
        app.pair.command(
            layout::Command::Split(Orientation::Vertical),
            DeskView::Write,
        );
        // The new tree is still pending. Outline is now below Write in the model.
        app.pair.command(
            layout::Command::FocusDirection(layout::Direction::Right),
            DeskView::Write,
        );
        assert_eq!(app.pair.saved.as_ref().unwrap().focus, DeskView::Read);
    }

    #[test]
    fn desk_round3_newer_view_switch_supersedes_a_queued_open() {
        let (_dir, mut app) = paired_app();
        let setup = "eDP-1:1280x800";
        app.pair.use_project(&app.project.root, setup.into());
        app.pair.check_screens_before_edit = true;
        app.pair_command(layout::Command::OpenBeside(DeskView::Read));
        assert_eq!(app.pair.edits_waiting_for_screens.len(), 1);
        app.switch_desk_view(DeskView::Study);
        assert_eq!(app.desk_view, DeskView::Study);
        let mut desk = desk_with_confirmed(Layout::pair(DeskView::Write, DeskView::Read));
        desk.close_all();
        feed_discovery(
            &mut desk,
            &app,
            DiscoveryPurpose::Edit,
            "HDMI-1:1920x1080",
            "HDMI-1",
        );
        desk.tick_state(&mut app);
        assert_eq!(app.desk_view, DeskView::Study);
        assert_eq!(app.pair.mode, Mode::Solo);
        assert_eq!(app.pair.setup_key, setup);
    }

    #[test]
    fn desk_round3_closes_both_new_windows_after_confirmation() {
        for replace_second_window in [false, true] {
            let (_dir, mut app) = paired_app();
            let mut desk = desk_with_confirmed(app.pair.saved.clone().unwrap());
            app.pair.command(
                layout::Command::OpenBeside(DeskView::Outline),
                DeskView::Read,
            );
            app.pair.command(
                layout::Command::OpenBeside(DeskView::Study),
                DeskView::Outline,
            );
            let mut surfaces = SurfaceTable::new();
            let outline = test_window(&mut surfaces, 2);
            let study = test_window(&mut surfaces, 3);
            let opening = app.pair.saved.as_ref().unwrap();
            desk.bind_opening(opening, 2, outline);
            desk.bind_opening(opening, 3, study);
            desk.close_slot(&mut app, 2, outline);
            desk.close_slot(&mut app, 3, study);
            desk.close_slot(&mut app, 3, study); // Repeated requests from one window coalesce.
            assert_eq!(desk.deferred_closes.len(), 2);
            let third_companion = if replace_second_window {
                test_window(&mut surfaces, 3)
            } else {
                study
            };
            desk.confirmed.clone_from(&app.pair.saved);
            apply_deferred_closes(
                &mut app,
                desk.deferred_closes,
                desk.confirmed.as_ref().unwrap(),
                |window| window == outline || window == third_companion,
            );
            let expected = if replace_second_window {
                vec![DeskView::Write, DeskView::Read, DeskView::Study]
            } else {
                vec![DeskView::Write, DeskView::Read]
            };
            assert_eq!(app.pair.saved.as_ref().unwrap().views(), expected);
        }
    }

    #[test]
    fn desk_round2_preview_stops_resubmitting_at_the_limit() {
        let mut drag = drag_on(Layout::pair(DeskView::Write, DeskView::Read));
        drag.ratio = Some(25);
        assert_eq!(drag.preview_ratio(), Some(100));
        drag.verified = 100;
        assert_eq!(drag.preview_ratio(), None);
        drag.ratio = Some(150);
        assert_eq!(drag.preview_ratio(), Some(150));
    }

    fn legacy_divider() -> (tempfile::TempDir, App, Desk) {
        let (dir, mut app) = paired_app();
        let layout = app.pair.saved.as_mut().unwrap();
        let Node::Container { shares, .. } = &mut layout.root else {
            unreachable!();
        };
        *shares = vec![50, 950];
        let mut desk = desk_with_confirmed(layout.clone());
        desk.drag = Some(Drag::new(layout.clone(), Orientation::Horizontal, 1200, 50));
        app.pair.pending = false;
        (dir, app, desk)
    }

    #[test]
    fn desk_round6_legacy_divider_click_does_not_preview_resize() {
        let (_dir, _app, desk) = legacy_divider();
        assert_eq!(desk.drag.as_ref().unwrap().preview_ratio(), None);
    }

    #[test]
    fn desk_round6_legacy_divider_click_does_not_commit_resize() {
        let (_dir, mut app, mut desk) = legacy_divider();
        let window = test_window(&mut SurfaceTable::new(), 0);
        let cell = CellPos { column: 4, row: 1 };
        let release = WindowEvent::PointerButton {
            window,
            cell,
            button: PointerButton::Left,
            pressed: false,
        };
        assert!(desk.drag_input(&mut app, &release, true));
        assert!(desk.drag.is_none());
        assert_eq!(app.pair.saved.as_ref().unwrap().pair_ratio(), Some(50));
        assert!(!app.pair.pending);

        let basis = app.pair.saved.clone().unwrap();
        desk.drag = Some(Drag::new(basis, Orientation::Horizontal, 1200, 50));
        let movement = WindowEvent::PointerMove {
            window,
            cell,
            pixel: (72, 16),
        };
        assert!(desk.drag_input(&mut app, &movement, true));
        assert_eq!(desk.drag.as_ref().unwrap().preview_ratio(), Some(100));
        assert!(desk.drag_input(&mut app, &release, true));
        assert_eq!(app.pair.saved.as_ref().unwrap().pair_ratio(), Some(100));
        assert!(app.pair.pending);
    }

    #[test]
    fn desk_round2_failed_open_preserves_newer_focus_in_the_recovered_pair() {
        let (_dir, mut app) = paired_app();
        let mut desk = desk_with_confirmed(app.pair.saved.clone().unwrap());
        app.pair.command(
            layout::Command::OpenBelow(DeskView::Outline),
            DeskView::Write,
        );
        let failed = app.pair.saved.clone().unwrap();
        app.pair.command(
            layout::Command::FocusDirection(layout::Direction::Right),
            DeskView::Write,
        );
        assert_eq!(app.pair.saved.as_ref().unwrap().focus, DeskView::Read);
        desk.fallback_or_fail(&mut app, &failed, Mode::Pair);
        let recovered = app.pair.saved.unwrap();
        assert_eq!(recovered.views(), [DeskView::Write, DeskView::Read]);
        assert_eq!(recovered.focus, DeskView::Read);
    }

    #[test]
    fn desk_round2_retired_slot_cannot_focus_a_closed_view() {
        let (_dir, mut app) = paired_app();
        app.pair.command(
            layout::Command::OpenBeside(DeskView::Outline),
            DeskView::Read,
        );
        app.pair.command(layout::Command::Close, DeskView::Read);
        app.pair.pending = false;
        let before = app.pair.saved.clone();
        let click = WindowEvent::PointerButton {
            window: companion_window(),
            cell: CellPos { column: 2, row: 2 },
            button: PointerButton::Left,
            pressed: true,
        };
        assert!(!activate_view_from_input(&mut app, DeskView::Read, &click));
        assert!(!app.pair.pending);
        assert_eq!(app.pair.saved, before);
    }

    #[test]
    fn desk_round7_narrow_notice_preserves_focus_loss() {
        let (_dir, mut app) = paired_app();
        app.pair.pending = false;
        app.bar_pointer = Some((1, 1));
        let event =
            notice_input(&app, false, Event::FocusLost).expect("focus loss reaches the app");
        crate::dispatch_event(&mut app, event, &mut false);
        assert!(app.bar_pointer.is_none());
        assert_eq!(app.desk_view, DeskView::Write);
        assert!(!app.pair.pending);
        assert_eq!(notice_input(&app, false, Event::Paste("text".into())), None);
    }

    #[test]
    fn desk_round2_notice_blocks_hidden_edit_keys_and_paste() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let (_dir, mut app) = paired_app();
        let delete = Event::Key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL));
        let expand = Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        assert_eq!(notice_input(&app, false, delete), None);
        assert_eq!(notice_input(&app, false, Event::Paste("text".into())), None);
        assert_eq!(notice_input(&app, false, expand.clone()), Some(expand));
        let equalise = Event::Key(KeyEvent::new(
            KeyCode::Char('e'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        ));
        assert_eq!(
            notice_input(&app, false, equalise.clone()),
            Some(equalise.clone())
        );
        app.deck
            .shortcuts
            .bindings
            .push(wros_sys::shortcuts::Binding {
                chord: "Ctrl+Alt+E".into(),
                action: wros_sys::shortcuts::Action::PinCurrent,
            });
        assert_eq!(notice_input(&app, false, equalise), None);
    }

    #[test]
    fn desk_round2_notice_blocks_mouse_hits_from_a_different_tile() {
        use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let (_dir, app) = paired_app();
        let click = Event::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 2,
            row: 0,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(notice_input(&app, false, click), None);
    }

    #[test]
    fn desk_round2_discovery_keeps_input_loop_free_when_sway_stalls() {
        let (dir, mut app) = paired_app();
        let sock = dir.path().join("sway.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let (release, wait) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            assert_eq!(read_ipc(&mut stream).unwrap().0, GET_TREE);
            let _ = wait.recv_timeout(Duration::from_secs(3));
        });
        let mut desk = desk_with_confirmed(app.pair.saved.clone().unwrap());
        desk.socket = Some(sock);
        let start = Instant::now();
        desk.tick_state(&mut app);
        release.send(()).unwrap();
        server.join().unwrap();
        assert!(start.elapsed() < Duration::from_millis(700));
    }

    #[test]
    fn desk_round2_first_split_refreshes_changed_or_unknown_screen_setup() {
        for old_setup in ["dock:1920x1080", layout::DEFAULT_SETUP] {
            let (dir, mut app) = paired_app();
            app.pair.use_project(&app.project.root, old_setup.into());
            let sock = dir.path().join("sway.sock");
            let server = spawn_solo_sway(&sock, Arc::new(Mutex::new(Vec::new())), 1);
            let mut desk = desk_with_confirmed(Layout::pair(DeskView::Write, DeskView::Read));
            desk.socket = Some(sock);
            desk.close_all();
            desk.tick_state(&mut app);
            app.pair_command(layout::Command::OpenBeside(DeskView::Read));
            let deadline = Instant::now() + Duration::from_secs(2);
            let layout = loop {
                if let Some(candidate) = desk.tick_state(&mut app) {
                    break candidate;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(app.pair.setup_key, "eDP-1:1280x800");
            assert_eq!(layout.views(), [DeskView::Write, DeskView::Read]);
            server.join().unwrap();
        }
    }

    #[test]
    fn desk_review_discovers_outputs_before_loading_the_project() {
        let (dir, mut app) = paired_app();
        let sock = dir.path().join("sway.sock");
        let server = spawn_solo_sway(&sock, Arc::new(Mutex::new(Vec::new())), 1);
        let mut desk = desk_with_confirmed(app.pair.saved.clone().unwrap());
        desk.socket = Some(sock);
        let deadline = Instant::now() + Duration::from_secs(2);
        while app.pair.setup_key.is_empty() {
            desk.tick_state(&mut app);
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.pair.setup_key, "eDP-1:1280x800");
        assert_eq!(app.pair.on, "eDP-1");
        server.join().unwrap();
    }

    #[test]
    fn desk_review_fallback_uses_the_applied_layout_and_mode_after_a_newer_request() {
        let (_dir, mut app) = paired_app();
        let applied = app.pair.saved.clone().unwrap();
        let mut desk = desk_with_confirmed(applied.clone());
        desk.full = Some(applied.focus_slot());
        app.pair.command(
            layout::Command::OpenBeside(DeskView::Outline),
            DeskView::Read,
        );
        let failed = app.pair.saved.clone().unwrap();
        desk.fallback_or_fail(&mut app, &failed, Mode::Pair);
        assert_eq!(app.pair.saved, Some(applied));
        assert_eq!(app.pair.mode, Mode::Focus);
        assert!(app.pair.pending);
        assert!(!app.msg.contains("restored"));
    }

    #[test]
    fn desk_review_fallback_keeps_an_applied_but_unsaved_resize() {
        let (_dir, mut app) = paired_app();
        app.pair.drag(600);
        let applied = app.pair.saved.clone().unwrap();
        let mut desk = desk_with_confirmed(applied.clone());
        app.pair.drag(700);
        let failed = app.pair.saved.clone().unwrap();
        desk.fallback_or_fail(&mut app, &failed, Mode::Pair);
        assert_eq!(app.pair.saved, Some(applied));
        assert!(app.pair.pending);
    }

    #[test]
    fn desk_review_failed_preview_cancels_the_drag() {
        let (_dir, mut app) = paired_app();
        let applied = app.pair.saved.clone().unwrap();
        let mut desk = desk_with_confirmed(applied.clone());
        desk.drag = Some(drag_on(applied.clone()));
        let mut failed = applied;
        assert!(failed.set_root_ratio(600));
        desk.fallback_or_fail(&mut app, &failed, Mode::Pair);
        assert!(desk.drag.is_none());
    }

    #[test]
    fn desk_review_swap_supersedes_the_divider_drag() {
        let (_dir, mut app) = paired_app();
        app.pair
            .use_project(&app.project.root, layout::DEFAULT_SETUP.into());
        app.pair
            .command(layout::Command::OpenBeside(DeskView::Read), DeskView::Write);
        let applied = app.pair.saved.clone().unwrap();
        let mut desk = desk_with_confirmed(applied.clone());
        desk.drag = Some(drag_on(applied));
        app.pair.command(layout::Command::Swap, DeskView::Write);
        assert_eq!(
            desk.tick_state(&mut app).unwrap().views(),
            [DeskView::Read, DeskView::Write]
        );
        assert!(desk.drag.is_none());
    }

    #[test]
    fn desk_review_unconfirmed_or_stale_companion_close_keeps_the_focused_view() {
        let (_dir, mut app) = paired_app();
        let mut desk = desk_with_confirmed(app.pair.saved.clone().unwrap());
        app.pair.command(
            layout::Command::OpenBelow(DeskView::Outline),
            DeskView::Read,
        );
        let requested = app.pair.saved.clone();
        let mut surfaces = SurfaceTable::new();
        let read = test_window(&mut surfaces, 1);
        let window = test_window(&mut surfaces, 2);
        desk.bind_opening(requested.as_ref().unwrap(), 2, window);
        desk.close_slot(&mut app, 2, window);
        assert_eq!(app.pair.saved, requested);
        assert_eq!(
            desk.deferred_closes,
            [DeferredClose {
                window,
                view: DeskView::Outline
            }]
        );
        app.pair.command(
            layout::Command::ReplaceWith(DeskView::Study),
            DeskView::Read,
        );
        let requested = app.pair.saved.clone();
        desk.close_slot(&mut app, 1, read);
        assert_eq!(app.pair.saved, requested);
    }

    #[test]
    fn desk_review_narrow_modal_blocks_confirmation_keys() {
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        let (_dir, app) = paired_app();
        let esc = Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        let widen = Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
        assert_eq!(notice_input(&app, true, esc.clone()), Some(esc));
        assert_eq!(notice_input(&app, true, widen.clone()), Some(widen));
        for code in [KeyCode::Enter, KeyCode::Char('y'), KeyCode::F(1)] {
            assert_eq!(
                notice_input(
                    &app,
                    true,
                    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
                ),
                None
            );
        }
        assert_eq!(notice_input(&app, true, Event::Paste("yes".into())), None);
    }

    #[test]
    fn late_companion_focus_notification_leaves_the_requested_view_focused() {
        for (orientation, ratio) in [
            (Orientation::Horizontal, 500u16),
            (Orientation::Vertical, 600),
        ] {
            let (_dir, mut app) = paired_app();
            let layout = app.pair.saved.as_mut().unwrap();
            layout.root = Node::Container {
                orientation,
                display: layout::DisplayMode::Split,
                shares: vec![ratio, 1000 - ratio],
                children: vec![Node::leaf(DeskView::Write), Node::leaf(DeskView::Read)],
            };
            let mut tree = FakeTree::new(1280, 800);
            assert!(tree.apply("[con_id=202] focus"));
            let event = WindowEvent::FocusGained {
                window: companion_window(),
            };
            let (_, tree) = confirm_layout(&mut app, tree);

            assert!(!activate_view_from_input(&mut app, DeskView::Read, &event));
            assert!(!app.pair.pending);
            assert_eq!(app.pair.saved.as_ref().unwrap().focus, DeskView::Write);
            assert_eq!(app.desk_view, DeskView::Write);
            assert_eq!(tree.focused_id(), Some(101));
        }
    }

    #[test]
    fn desk_round6_untranslated_keys_cannot_activate_the_new_companion() {
        let (_dir, mut app) = paired_app();
        app.pair.saved = Some(Layout::pair(DeskView::Write, DeskView::Study));
        let mut tree = FakeTree::new(1280, 800);
        assert!(tree.apply("[con_id=202] focus"));
        let (_, tree) = confirm_layout(&mut app, tree);
        assert_eq!(tree.focused_id(), Some(101));

        let window = companion_window();
        for keysym in [0xffe3, 0xffe9, 0xffe1] {
            let event = WindowEvent::Key {
                window,
                keysym,
                text: None,
                modifiers: Default::default(),
                pressed: true,
            };
            assert_eq!(wros_wayland::to_crossterm_event(&event), None);
            assert!(!activate_view_from_input(&mut app, DeskView::Study, &event));
            assert_eq!(app.pair.saved.as_ref().unwrap().focus, DeskView::Write);
            assert_eq!(app.desk_view, DeskView::Write);
            assert!(!app.pair.pending);
        }
        let key = WindowEvent::Key {
            window,
            keysym: u32::from(b'k'),
            text: Some("k".into()),
            modifiers: Default::default(),
            pressed: true,
        };
        assert!(wros_wayland::to_crossterm_event(&key).is_some());
        assert!(activate_view_from_input(&mut app, DeskView::Study, &key));
        assert_eq!(app.pair.saved.as_ref().unwrap().focus, DeskView::Study);
        assert_eq!(app.desk_view, DeskView::Study);
        assert!(app.pair.pending);
    }

    #[test]
    fn desk_round7_companion_input_supersedes_only_queued_opens() {
        for use_key in [false, true] {
            let (_dir, mut app) = paired_app();
            let (_, tree) = confirm_layout(&mut app, FakeTree::new(1280, 800));
            app.pair.check_screens_before_edit = true;
            let open = layout::Command::OpenBelow(DeskView::Outline);
            app.pair_command(open);
            app.pair
                .queue_screen_edit(layout::Command::Close, DeskView::Write);
            let queued = app.pair.edits_waiting_for_screens.clone();
            assert_eq!(queued.len(), 2);

            let window = companion_window();
            let click = WindowEvent::PointerButton {
                window,
                cell: CellPos { column: 1, row: 1 },
                button: PointerButton::Left,
                pressed: true,
            };
            let key = |keysym, text| WindowEvent::Key {
                window,
                keysym,
                text,
                modifiers: Default::default(),
                pressed: true,
            };
            assert!(activate_view_from_input(&mut app, DeskView::Write, &click));
            for keysym in [0xffe3, 0xffe9, 0xffe1] {
                assert!(!activate_view_from_input(
                    &mut app,
                    DeskView::Read,
                    &key(keysym, None)
                ));
            }
            assert!(!activate_view_from_input(
                &mut app,
                DeskView::Read,
                &WindowEvent::FocusGained { window }
            ));
            assert_eq!(app.pair.edits_waiting_for_screens, queued);

            let event = if use_key {
                key(u32::from(b'k'), Some("k".into()))
            } else {
                click
            };
            assert!(activate_view_from_input(&mut app, DeskView::Read, &event));
            assert_eq!(app.pair.edits_waiting_for_screens, queued[1..]);
            let (_, tree) = confirm_layout(&mut app, tree);
            assert_eq!(tree.focused_id(), Some(202));
            Desk::replay_screen_edits(&mut app);
            assert_eq!(app.pair.saved.as_ref().unwrap().views(), [DeskView::Read]);
            assert_eq!(app.desk_view, DeskView::Read);
        }
    }

    #[test]
    fn clicking_the_companion_after_confirmation_keeps_it_focused() {
        let (_dir, mut app) = paired_app();
        let (_, mut tree) = confirm_layout(&mut app, FakeTree::new(1280, 800));
        assert!(tree.apply("[con_id=202] focus"));
        let window = companion_window();
        let enter = WindowEvent::FocusGained { window };
        assert!(!activate_view_from_input(&mut app, DeskView::Read, &enter));
        let click = WindowEvent::PointerButton {
            window,
            cell: CellPos { column: 1, row: 1 },
            button: PointerButton::Left,
            pressed: true,
        };
        assert!(activate_view_from_input(&mut app, DeskView::Read, &click));
        let (commands, tree) = confirm_layout(&mut app, tree);
        assert_eq!(commands, ["[con_id=202] focus"]);
        assert_eq!(tree.focused_id(), Some(202));
        assert_eq!(app.pair.saved.as_ref().unwrap().focus, DeskView::Read);
        assert_eq!(app.desk_view, DeskView::Read);
        assert!(!app.pair.pending);
    }

    const MAGIC: &[u8; 6] = b"i3-ipc";
    const RUN_COMMAND: u32 = 0;
    const GET_TREE: u32 = 4;

    fn read_ipc(stream: &mut impl Read) -> io::Result<(u32, String)> {
        let mut header = [0u8; 14];
        stream.read_exact(&mut header)?;
        assert_eq!(&header[..6], MAGIC);
        let len = u32::from_le_bytes(header[6..10].try_into().unwrap()) as usize;
        let kind = u32::from_le_bytes(header[10..14].try_into().unwrap());
        let mut body = vec![0u8; len];
        stream.read_exact(&mut body)?;
        Ok((kind, String::from_utf8(body).unwrap()))
    }

    fn write_ipc(stream: &mut impl Write, kind: u32, payload: &str) -> io::Result<()> {
        let mut header = [0u8; 14];
        header[..6].copy_from_slice(MAGIC);
        header[6..10].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        header[10..14].copy_from_slice(&kind.to_le_bytes());
        stream.write_all(&header)?;
        stream.write_all(payload.as_bytes())
    }

    fn spawn_solo_sway(
        socket: &std::path::Path,
        commands: Arc<Mutex<Vec<String>>>,
        connections: usize,
    ) -> std::thread::JoinHandle<()> {
        let listener = UnixListener::bind(socket).unwrap();
        let pid = std::process::id();
        std::thread::spawn(move || {
            let mut fullscreen = false;
            for _ in 0..connections {
                let (mut stream, _) = listener.accept().unwrap();
                while let Ok((kind, payload)) = read_ipc(&mut stream) {
                    match kind {
                        GET_TREE => {
                            let mode = u8::from(fullscreen);
                            let tree = format!(
                                r#"{{"id":1,"type":"output","name":"eDP-1","layout":"splith","rect":{{"x":0,"y":0,"width":1280,"height":800}},"nodes":[{{"id":10,"pid":{pid},"app_id":"wros.grimoire","focused":true,"fullscreen_mode":{mode},"rect":{{"x":0,"y":0,"width":1280,"height":800}},"nodes":[]}}]}}"#
                            );
                            write_ipc(&mut stream, GET_TREE, &tree).unwrap();
                        }
                        RUN_COMMAND => {
                            if payload.contains("fullscreen enable") {
                                fullscreen = true;
                            } else if payload.contains("fullscreen disable") {
                                fullscreen = false;
                            }
                            commands.lock().unwrap().push(payload);
                            write_ipc(&mut stream, RUN_COMMAND, r#"[{"success":true}]"#).unwrap();
                        }
                        other => panic!("unexpected sway IPC message type {other}"),
                    }
                }
            }
        })
    }

    #[test]
    fn switching_from_paired_project_to_solo_project_never_reopens_pair() {
        let base = tempfile::tempdir().unwrap();
        let sock = base.path().join("sway.sock");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let server = spawn_solo_sway(&sock, commands.clone(), 2);

        let old_project = base.path().join("Grimoire");
        let tidal_root = base.path().join("Tidal Field Notes");
        std::fs::create_dir(&tidal_root).unwrap();
        project::scaffold(&tidal_root).unwrap();

        let mut app = App::with(
            Project::load(&tidal_root).unwrap(),
            Setup {
                music: Default::default(),
                theme: crate::theme::default_theme(),
                settings: Default::default(),
                background: false,
            },
        )
        .unwrap();
        app.commonplace
            .set_paths(base.path().join("library"), base.path().join("cache"));
        app.commonplace
            .set_epub_data_dir(base.path().join("profile"));
        app.pair.set_record_dir(base.path().join("profile"));

        let previous = Layout::pair(DeskView::Write, DeskView::Read);
        let (stale_tx, stale_rx) = mpsc::sync_channel(1);
        stale_tx.send(Ok(None)).unwrap();

        let mut desk = Desk {
            socket: Some(sock),
            flight: Some(Flight {
                layout: Some(previous),
                mode: Mode::Pair,
                preview: false,
                project: old_project,
                setup: "eDP-1:1280x800".into(),
                solo_rollback: None,
                result: stale_rx,
            }),
            ..Desk::default()
        };

        let deadline = Instant::now() + Duration::from_secs(5);
        while !app.pair.project_is(&app.project.root) {
            assert!(Instant::now() < deadline, "screen discovery timed out");
            assert!(desk.tick_state(&mut app).is_none());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(app.pair.mode, Mode::Solo);
        assert!(app.pair.saved.is_none());
        assert!(desk.confirmed.is_none());
        assert!(desk.flight.is_none());

        app.pair.pending = true;
        assert!(desk.tick_state(&mut app).is_none());
        assert!(desk.flight.is_some());

        let deadline = Instant::now() + Duration::from_secs(5);
        while desk.flight.is_some() {
            assert!(Instant::now() < deadline, "solo sway flight timed out");
            assert!(desk.tick_state(&mut app).is_none());
            std::thread::sleep(Duration::from_millis(10));
        }

        for _ in 0..5 {
            assert!(desk.tick_state(&mut app).is_none());
            assert_eq!(app.pair.mode, Mode::Solo);
            assert!(app.pair.saved.is_none());
            assert!(!app.pair.pending);
            assert!(desk.companions.is_empty());
            assert!(desk.confirmed.is_none());
            assert!(desk.flight.is_none());
        }

        server.join().unwrap();
        let sent = commands.lock().unwrap();
        assert_eq!(*sent, vec!["[con_id=10] fullscreen enable"]);
    }
}
