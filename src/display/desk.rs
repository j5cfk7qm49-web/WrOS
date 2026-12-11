//! Drives the graphical multi-view desk surfaces (up to 4 views) and keeps
//! each window's events on its own view.

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::Event;
use wros_wayland::{PixelSize, PointerButton, WindowConfig, WindowEvent};

use crate::app::layout::{self, Layout, Mode, Node, Orientation};
use crate::app::outline::DeskView;
use crate::app::{App, Overlay};

use super::backend::{Backend, WaylandState};
use super::sway::{self, Arrange, Tiles};
use super::{InputEvent, Terminal, frame_pictures};

pub struct Desk {
    socket: Option<PathBuf>,
    companions: Vec<Terminal>,
    opening: Option<Instant>,
    flight: Option<Flight>,
    confirmed: Option<Layout>,
    tiles: Option<Tiles>,
    full: Option<usize>,
    drag: Option<Drag>,
}

struct Flight {
    layout: Option<Layout>,
    mode: Mode,
    preview: bool,
    project: PathBuf,
    result: Receiver<io::Result<Option<Tiles>>>,
}

struct Drag {
    basis: Layout,
    orientation: Orientation,
    total: u32,
    ratio: u16,
    verified: u16,
}

fn wayland(terminal: &Terminal) -> Option<&WaylandState> {
    match terminal.backend() {
        Backend::Wayland(state) => Some(state),
        _ => None,
    }
}

fn two_view_axis(layout: &Layout) -> Option<(Orientation, u16)> {
    if let Node::Container {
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
        Self {
            socket,
            companions: Vec::new(),
            opening: None,
            flight: None,
            confirmed: None,
            tiles: None,
            full: None,
            drag: None,
        }
    }

    fn open_one(&mut self, primary: &WaylandState) -> io::Result<()> {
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
        self.opening = Some(Instant::now());
        Ok(())
    }

    fn sync_window_count(
        &mut self,
        primary: &WaylandState,
        target_leaves: usize,
    ) -> io::Result<()> {
        let wanted = target_leaves.saturating_sub(1);
        while self.companions.len() > wanted {
            if let Some(terminal) = self.companions.pop()
                && let Some(state) = wayland(&terminal)
            {
                state.presenter.borrow_mut().close_window(state.id);
            }
        }
        while self.companions.len() < wanted {
            self.open_one(primary)?;
        }
        Ok(())
    }

    fn close_all(&mut self) -> bool {
        if self.companions.is_empty() {
            return false;
        }
        for terminal in self.companions.drain(..) {
            if let Some(state) = wayland(&terminal) {
                state.presenter.borrow_mut().close_window(state.id);
            }
        }
        self.opening = None;
        self.tiles = None;
        self.confirmed = None;
        self.full = None;
        self.drag = None;
        true
    }

    fn submit(&mut self, app: &App, layout: Option<Layout>, preview: bool) -> io::Result<()> {
        let socket = self
            .socket
            .clone()
            .ok_or_else(|| io::Error::other("sway socket missing"))?;
        let mode = app.pair.mode;
        crate::console_lock::log_desk_event(&format!(
            "arranging {} views ({mode:?}, preview {preview})",
            layout.as_ref().map_or(1, Layout::leaf_count)
        ));
        let request = layout.clone().map_or(Arrange::Solo, |layout| {
            let fullscreen = (mode == Mode::Focus).then(|| layout.focus_slot());
            Arrange::Layout(layout, fullscreen)
        });
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("desk-sway".into())
            .spawn(move || {
                let _ = send.send(sway::arrange(&socket, request));
            })?;
        self.flight = Some(Flight {
            layout,
            mode,
            preview,
            project: app.project.root.clone(),
            result,
        });
        Ok(())
    }

    fn fail_to_solo(&mut self, app: &mut App) {
        let was_multi = self.close_all();
        app.pair.failed();
        app.msg = layout::UNAVAILABLE.into();
        if was_multi {
            if self.flight.is_none() {
                let _ = self.submit(app, None, false);
            } else {
                app.pair.pending = true;
            }
        }
    }

    #[track_caller]
    fn fallback_or_fail(&mut self, app: &mut App, failed_layout: Option<&Layout>) {
        let at = std::panic::Location::caller();
        crate::console_lock::log_desk_event(&format!(
            "falling back from {} views (desk.rs:{})",
            failed_layout.map_or(0, Layout::leaf_count),
            at.line()
        ));
        // Fall back to the last confirmed layout if it differs from the one that failed.
        if let Some(prev) = self.confirmed.clone()
            && prev.is_multi()
            && failed_layout != Some(&prev)
        {
            app.pair.revert_to_confirmed();
            app.pair.pending = true;
            app.msg = "Could not apply layout; restored previous arrangement.".into();
            return;
        }
        self.fail_to_solo(app);
    }

    pub fn tick(&mut self, terminal: &Terminal, app: &mut App) {
        let Some(primary) = wayland(terminal).filter(|_| self.socket.is_some()) else {
            return;
        };
        let Some(layout) = self.tick_state(app) else {
            return;
        };
        let leaf_count = layout.leaf_count();
        if self.sync_window_count(primary, leaf_count).is_err() {
            self.fallback_or_fail(app, Some(&layout));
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
                    self.fallback_or_fail(app, Some(&layout));
                }
                return;
            }
            self.opening = None;
        }
        let (mut target, preview) = if let Some(drag) = &self.drag {
            if drag.ratio == drag.verified {
                return;
            }
            let mut target = drag.basis.clone();
            if let Node::Container { shares, .. } = &mut target.root
                && shares.len() == 2
            {
                let clamped = drag
                    .ratio
                    .clamp(layout::MIN_SHARE, 1000 - layout::MIN_SHARE);
                shares[0] = clamped;
                shares[1] = 1000 - clamped;
            }
            (target, true)
        } else {
            (layout, false)
        };
        if app.pair.pending
            || preview
            || self.confirmed.as_ref() != Some(&target)
            || self.tiles.is_none()
        {
            if !target.contains(target.focus) {
                target.focus = target.views()[0];
            }
            if self.submit(app, Some(target.clone()), preview).is_err() {
                self.fallback_or_fail(app, Some(&target));
            }
        }
    }

    fn tick_state(&mut self, app: &mut App) -> Option<Layout> {
        // A project switch constructs a fresh App. Its Wayland connection is
        // still the one owned by this desk.
        app.pair.available = true;
        if app.pair.use_project(&app.project.root) {
            let was_multi = self.close_all();
            let saved = app.pair.saved.clone();
            if let Some(layout) = saved.as_ref() {
                for view in layout.views() {
                    if let Err(error) = app.prepare_paired_view(view) {
                        app.pair.failed();
                        app.msg = format!("{} {error}", layout::UNAVAILABLE);
                        break;
                    }
                }
                if let Some(hash) = &layout.book {
                    app.restore_paired_epub(hash);
                }
            }
            if was_multi && app.pair.mode == Mode::Solo {
                app.pair.pending = true;
            }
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
            let expected_companions = flight
                .layout
                .as_ref()
                .map_or(0, |l| l.leaf_count().saturating_sub(1));
            if flight.project == app.project.root
                && (flight.layout.is_none() || self.companions.len() == expected_companions)
            {
                match result {
                    Err(_) => {
                        self.fallback_or_fail(app, flight.layout.as_ref());
                        return None;
                    }
                    Ok(tiles) => {
                        if let Some(t) = &tiles
                            && !t.outputs.is_empty()
                        {
                            app.pair.set_setup_key(&t.outputs);
                        }
                        self.full = if flight.mode == Mode::Focus {
                            tiles.as_ref().map(|t| t.focus)
                        } else {
                            None
                        };
                        self.tiles = tiles;
                        let matching =
                            app.pair.mode == flight.mode && app.pair.saved == flight.layout;
                        if let Some(layout) = &flight.layout {
                            if matching {
                                app.activate_paired_view(layout.focus);
                            }
                            if !layout.contains(DeskView::Read)
                                || self.full.is_some() && layout.focus != DeskView::Read
                            {
                                app.retire_paired_reader_pictures();
                            }
                            self.confirmed = Some(layout.clone());
                            if flight.preview
                                && let Some(drag) = &mut self.drag
                                && let Some((_, ratio)) = two_view_axis(layout)
                            {
                                drag.verified = ratio;
                            }
                        }
                        let solo = flight.layout.is_none() && app.pair.mode == Mode::Solo;
                        if !flight.preview
                            && (matching || solo)
                            && let Err(error) = app.pair.confirmation()
                        {
                            app.msg = format!("Could not remember this arrangement · {error}");
                        }
                    }
                }
            }
        }

        if app.pair.mode == Mode::Solo {
            if app.desk_view != DeskView::Read {
                app.retire_paired_reader_pictures();
            }
            if self.close_all() || app.pair.pending {
                let _ = self.submit(app, None, false);
            }
            return None;
        }
        if let Some(hash) = app.paired_epub_hash()
            && let Some(layout) = &mut app.pair.saved
            && layout.contains(DeskView::Read)
            && layout.book.as_deref() != Some(hash.as_str())
        {
            layout.book = Some(hash);
            app.pair.pending = true;
        }
        app.pair.saved.clone().filter(Layout::is_multi)
    }

    pub fn draw(&mut self, primary: &mut Terminal, app: &mut App) -> Option<io::Result<()>> {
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
        let views = layout.views();
        if views.len() != 1 + self.companions.len() {
            for companion in &mut self.companions {
                if companion.draw(|_| {}).is_err() {
                    self.fail_to_solo(app);
                    break;
                }
            }
            return None;
        }
        let primary_grip = if self.full.is_none() {
            two_view_axis(&layout).map(|(ori, _)| ori)
        } else {
            None
        };
        if let Some(slot) = self.full {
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
        let slot = self.slot_for_window(primary, event.window())?;
        let is_primary = slot == 0;
        if matches!(event, WindowEvent::CloseRequested { .. }) && !is_primary {
            if let Some(layout) = &self.confirmed
                && let Some(&view) = layout.views().get(slot)
            {
                app.activate_paired_view(view);
                if let Some(saved) = &mut app.pair.saved {
                    saved.focus = view;
                }
            }
            app.pair_command(layout::Command::Close);
            return None;
        }
        if self.divider(primary, app, &event, is_primary) {
            return None;
        }
        let Some(layout) = self.confirmed.clone() else {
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
                app.pair.pending = true;
            }
            return None;
        }
        if self.full.is_some_and(|wide| wide != slot) {
            return None;
        }
        let primary_grip = two_view_axis(&layout).map(|(ori, _)| ori);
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
                WindowEvent::PointerScroll { cell, vertical, .. } if vertical != 0 => {
                    let (target, grip) = if is_primary {
                        (Some(primary), primary_grip)
                    } else {
                        (self.companions.get_mut(slot - 1), None)
                    };
                    if let Some(target) = target {
                        draw_view(target, app, (view, grip), true, false).ok()?;
                        let active = app.desk_view;
                        app.desk_view = view;
                        app.on_scroll(cell.column, cell.row, vertical > 0);
                        app.desk_view = active;
                    }
                    return None;
                }
                _ => {
                    if !activate_view_from_input(app, view, &event) {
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
        wros_wayland::to_crossterm_event(&event)
    }

    fn divider(
        &mut self,
        primary: &Terminal,
        app: &mut App,
        event: &WindowEvent,
        first: bool,
    ) -> bool {
        if let Some(drag) = &mut self.drag {
            match event {
                WindowEvent::PointerMove { pixel, .. } if first => {
                    let axis = if drag.orientation == Orientation::Horizontal {
                        pixel.0
                    } else {
                        pixel.1
                    };
                    let size = u32::try_from(axis).unwrap_or(0).min(drag.total);
                    drag.ratio = u16::try_from(u64::from(size) * 1000 / u64::from(drag.total))
                        .unwrap_or(999)
                        .clamp(1, 999);
                    return true;
                }
                WindowEvent::PointerButton {
                    button: PointerButton::Left,
                    pressed: false,
                    ..
                } if first => {
                    let ratio = drag.ratio;
                    self.drag = None;
                    app.pair.drag(ratio);
                    return true;
                }
                WindowEvent::Key {
                    keysym: 0xff1b,
                    pressed: true,
                    ..
                } => {
                    self.drag = None;
                    app.pair.pending = true;
                    return true;
                }
                WindowEvent::FocusLost { .. } | WindowEvent::PointerLeft { .. } if first => {
                    self.drag = None;
                    app.pair.pending = true;
                }
                _ => {}
            }
        }
        let (Some(layout), Some(tiles), Some(state)) =
            (&self.confirmed, &self.tiles, wayland(primary))
        else {
            return false;
        };
        let Some((orientation, ratio)) = two_view_axis(layout) else {
            return false;
        };
        if !first || self.full.is_some() || app.pair_modal() {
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
        self.drag = Some(Drag {
            basis: layout.clone(),
            orientation,
            total: span,
            ratio,
            verified: ratio,
        });
        true
    }
}

fn activate_view_from_input(app: &mut App, view: DeskView, event: &WindowEvent) -> bool {
    // A keyboard enter queued during mapping can arrive after IPC has already
    // focused the requested tile. Only writer input should change the saved focus.
    if !matches!(
        event,
        WindowEvent::PointerButton { pressed: true, .. } | WindowEvent::Key { pressed: true, .. }
    ) {
        return false;
    }
    app.activate_paired_view(view);
    if let Some(layout) = &mut app.pair.saved {
        layout.focus = view;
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
    app.focus_mode = view == DeskView::Write && fullscreen;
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
        app.pair.available = true;
        app.pair
            .command(layout::Command::PairWith(DeskView::Read), DeskView::Write);
        (dir, app)
    }

    fn companion_window() -> WindowId {
        SurfaceTable::new()
            .open_window(
                WindowConfig::new(sway::VIEW_IDS[1], "Grimoire"),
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
    ) -> std::thread::JoinHandle<()> {
        let listener = UnixListener::bind(socket).unwrap();
        let pid = std::process::id();
        let tree = format!(
            r#"{{"id":1,"layout":"splith","rect":{{"x":0,"y":0,"width":1280,"height":800}},"nodes":[{{"id":10,"pid":{pid},"app_id":"wros.grimoire","focused":true,"fullscreen_mode":0,"rect":{{"x":0,"y":0,"width":1280,"height":800}},"nodes":[]}}]}}"#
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
    fn switching_from_paired_project_to_solo_project_never_reopens_pair() {
        let base = tempfile::tempdir().unwrap();
        let sock = base.path().join("sway.sock");
        let commands = Arc::new(Mutex::new(Vec::new()));
        let server = spawn_solo_sway(&sock, commands.clone());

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

        let previous = Layout::pair(DeskView::Write, DeskView::Read);
        let (stale_tx, stale_rx) = mpsc::sync_channel(1);
        stale_tx.send(Ok(None)).unwrap();

        let mut desk = Desk {
            socket: Some(sock),
            companions: Vec::new(),
            opening: None,
            flight: Some(Flight {
                layout: Some(previous),
                mode: Mode::Pair,
                preview: false,
                project: old_project,
                result: stale_rx,
            }),
            confirmed: None,
            tiles: None,
            full: None,
            drag: None,
        };

        assert!(desk.tick_state(&mut app).is_none());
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
