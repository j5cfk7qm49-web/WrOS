//! Drives the optional companion surface and keeps its events on its view.

use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::Event;
use wros_wayland::{PixelSize, PointerButton, WindowConfig, WindowEvent};

use crate::app::outline::DeskView;
use crate::app::pair::{self, Mode, Orientation, Pair};
use crate::app::{App, Overlay};

use super::backend::{Backend, WaylandState};
use super::sway::{self, Arrange, Tiles};
use super::{InputEvent, Terminal, frame_pictures};

pub struct Desk {
    socket: Option<PathBuf>,
    companion: Option<Terminal>,
    opening: Option<Instant>,
    flight: Option<Flight>,
    confirmed: Option<Pair>,
    tiles: Option<Tiles>,
    full: Option<usize>,
    small: bool,
    drag: Option<Drag>,
}

struct Flight {
    pair: Option<Pair>,
    mode: Mode,
    preview: bool,
    project: PathBuf,
    result: Receiver<io::Result<Option<Tiles>>>,
}

struct Drag {
    basis: Pair,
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

impl Desk {
    pub fn new(terminal: &Terminal, app: &mut App) -> Self {
        let socket = wayland(terminal)
            .and_then(|_| std::env::var_os("SWAYSOCK"))
            .map(PathBuf::from);
        app.pair.available = socket.is_some();
        Self {
            socket,
            companion: None,
            opening: None,
            flight: None,
            confirmed: None,
            tiles: None,
            full: None,
            small: false,
            drag: None,
        }
    }

    fn open(&mut self, primary: &WaylandState) -> io::Result<()> {
        let id = primary.presenter.borrow_mut().open_window(
            WindowConfig::new(sway::COMPANION, "Grimoire"),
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
            Ok(terminal) => self.companion = Some(terminal),
            Err(error) => {
                primary.presenter.borrow_mut().close_window(id);
                return Err(error);
            }
        }
        self.opening = Some(Instant::now());
        Ok(())
    }

    fn close(&mut self) -> bool {
        if let Some(terminal) = self.companion.take() {
            if let Some(state) = wayland(&terminal) {
                state.presenter.borrow_mut().close_window(state.id);
            }
            self.opening = None;
            self.tiles = None;
            self.confirmed = None;
            self.full = None;
            self.drag = None;
            true
        } else {
            false
        }
    }

    fn submit(&mut self, app: &App, pair: Option<Pair>, preview: bool) -> io::Result<()> {
        let socket = self
            .socket
            .clone()
            .ok_or_else(|| io::Error::other("sway socket missing"))?;
        let mode = app.pair.mode;
        let request = pair.clone().map_or(Arrange::Solo, |pair| {
            let fullscreen = (mode == Mode::Focus).then(|| pair.focus_slot());
            Arrange::Pair(pair, fullscreen)
        });
        let (send, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("desk-sway".into())
            .spawn(move || {
                let _ = send.send(sway::arrange(&socket, request));
            })?;
        self.flight = Some(Flight {
            pair,
            mode,
            preview,
            project: app.project.root.clone(),
            result,
        });
        Ok(())
    }

    fn fail(&mut self, app: &mut App) {
        let was_paired = self.close();
        app.pair.failed();
        app.msg = pair::UNAVAILABLE.into();
        if was_paired {
            if self.flight.is_none() {
                let _ = self.submit(app, None, false);
            } else {
                app.pair.pending = true;
            }
        }
    }

    pub fn tick(&mut self, terminal: &Terminal, app: &mut App) {
        let Some(primary) = wayland(terminal).filter(|_| self.socket.is_some()) else {
            return;
        };
        let Some(pair) = self.tick_state(app, |pair| {
            primary
                .presenter
                .borrow()
                .window(primary.id)
                .is_some_and(|slot| {
                    pair.fits(
                        slot.pixels_size.width / slot.scale,
                        slot.pixels_size.height / slot.scale,
                    )
                })
        }) else {
            return;
        };
        if self.companion.is_none() && self.open(primary).is_err() {
            self.fail(app);
            return;
        }
        if let Some(since) = self.opening {
            let mapped = self
                .companion
                .as_ref()
                .and_then(wayland)
                .is_some_and(|companion| {
                    primary
                        .presenter
                        .borrow()
                        .window(companion.id)
                        .is_some_and(|slot| slot.presented_frames != 0)
                });
            if !mapped {
                if since.elapsed() >= Duration::from_secs(1) {
                    self.fail(app);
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
            target.ratio = drag.ratio;
            (target, true)
        } else {
            (pair, false)
        };
        if app.pair.pending
            || preview
            || self.confirmed.as_ref() != Some(&target)
            || self.tiles.is_none()
        {
            if !target.views.contains(&target.focus) {
                target.focus = target.views[0];
            }
            if self.submit(app, Some(target), preview).is_err() {
                self.fail(app);
            }
        }
    }

    fn tick_state(
        &mut self,
        app: &mut App,
        primary_fits: impl FnOnce(&Pair) -> bool,
    ) -> Option<Pair> {
        // A project switch constructs a fresh App. Its Wayland connection is
        // still the one owned by this desk.
        app.pair.available = true;
        if app.pair.use_project(&app.project.root) {
            let was_paired = self.close();
            self.small = false;
            let saved = app.pair.saved.clone();
            if let Some(pair) = saved.as_ref() {
                for view in pair.views {
                    if let Err(error) = app.prepare_paired_view(view) {
                        app.pair.failed();
                        app.msg = format!("{} {error}", pair::UNAVAILABLE);
                        break;
                    }
                }
                if let Some(hash) = &pair.book {
                    app.restore_paired_epub(hash);
                }
            }
            if was_paired && app.pair.mode == Mode::Solo {
                app.pair.pending = true;
            }
        }

        if let Some(flight) = &self.flight {
            let result = match flight.result.try_recv() {
                Ok(value) => value,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => Err(io::Error::other("sway worker stopped")),
            };
            let flight = self.flight.take()?;
            if flight.project == app.project.root
                && (flight.pair.is_none() || self.companion.is_some())
            {
                match result {
                    Err(_) => {
                        self.fail(app);
                        return None;
                    }
                    Ok(None) if flight.pair.is_some() => {
                        self.close();
                        let _ = self.submit(app, None, false);
                        self.small = true;
                        app.pair.mode = Mode::Solo;
                        app.pair.pending = false;
                        app.msg =
                            "There is only room for one view. Switch views to keep working.".into();
                        return None;
                    }
                    Ok(tiles) => {
                        self.tiles = tiles;
                        self.full = if flight.mode == Mode::Focus {
                            tiles.map(|tiles| tiles.focus)
                        } else {
                            None
                        };
                        let matching =
                            app.pair.mode == flight.mode && app.pair.saved == flight.pair;
                        if let Some(pair) = &flight.pair {
                            if matching {
                                app.activate_paired_view(pair.focus);
                            }
                            if !pair.views.contains(&DeskView::Read)
                                || self.full.is_some() && pair.focus != DeskView::Read
                            {
                                app.retire_paired_reader_pictures();
                            }
                            self.confirmed = Some(pair.clone());
                            if flight.preview
                                && let Some(drag) = &mut self.drag
                            {
                                drag.verified = pair.ratio;
                            }
                        }
                        let solo =
                            flight.pair.is_none() && app.pair.mode == Mode::Solo && !self.small;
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

        if self.small
            && let Some(pair) = &app.pair.saved
            && pair.views.contains(&app.desk_view)
            && primary_fits(pair)
        {
            self.small = false;
            app.pair.mode = Mode::Pair;
            app.pair.pending = true;
        }
        if self.small && app.pair.mode != Mode::Solo {
            // Requests still switch the visible view while the output is small.
            // Wait for space before mapping the companion again.
            app.pair.mode = Mode::Solo;
            app.pair.pending = false;
            return None;
        }
        if app.pair.mode == Mode::Solo {
            if app.desk_view != DeskView::Read {
                app.retire_paired_reader_pictures();
            }
            if self.close() || app.pair.pending {
                let _ = self.submit(app, None, false);
            }
            return None;
        }
        if let Some(hash) = app.paired_epub_hash()
            && let Some(pair) = &mut app.pair.saved
            && pair.views.contains(&DeskView::Read)
            && pair.book.as_deref() != Some(hash.as_str())
        {
            pair.book = Some(hash);
            app.pair.pending = true;
        }
        app.pair.saved.clone()
    }

    pub fn draw(&mut self, primary: &mut Terminal, app: &mut App) -> Option<io::Result<()>> {
        let companion = self.companion.as_mut()?;
        let Some(pair) = self.confirmed.as_ref() else {
            if companion.draw(|_| {}).is_err() {
                self.fail(app);
            }
            return None;
        };
        let grip = self.full.is_none().then_some(pair.orientation);
        let first = (pair.views[0], grip);
        let second = (pair.views[1], None);
        if let Some(slot) = self.full {
            if slot == 0 {
                return Some(draw_view(primary, app, first, false, true));
            }
            if draw_view(companion, app, second, false, true).is_ok() {
                return Some(Ok(()));
            }
        } else if app.desk_view == pair.views[0] {
            if draw_view(companion, app, second, true, false).is_ok() {
                return Some(draw_view(primary, app, first, true, false));
            }
        } else {
            if let Err(error) = draw_view(primary, app, first, true, false) {
                return Some(Err(error));
            }
            if draw_view(companion, app, second, true, false).is_ok() {
                return Some(Ok(()));
            }
        }
        self.fail(app);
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
        let is_primary = wayland(primary).is_some_and(|state| state.id == event.window());
        let is_companion = self
            .companion
            .as_ref()
            .and_then(wayland)
            .is_some_and(|state| state.id == event.window());
        if !is_primary && !is_companion {
            return None;
        }
        if matches!(event, WindowEvent::CloseRequested { .. }) && is_companion {
            app.pair_command(pair::Command::Close);
            return None;
        }
        if self.divider(primary, app, &event, is_primary) {
            return None;
        }
        let Some(pair) = &self.confirmed else {
            return is_primary
                .then(|| wros_wayland::to_crossterm_event(&event))
                .flatten();
        };
        let slot = usize::from(is_companion);
        let view = pair.views[slot];
        if let WindowEvent::Resized { pixels, .. } = event
            && self.flight.is_none()
            && self.full.is_none()
            && let Some(tiles) = self.tiles
        {
            let state = if is_primary {
                wayland(primary)
            } else {
                self.companion.as_ref().and_then(wayland)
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
            if pixels.width / scale != tiles.slots[slot].width
                || pixels.height / scale != tiles.slots[slot].height
            {
                self.drag = None;
                app.pair.pending = true;
            }
            return None;
        }
        if self.full.is_some_and(|wide| wide != slot) {
            return None;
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
                WindowEvent::PointerScroll { cell, vertical, .. } if vertical != 0 => {
                    // The shared App's hit targets describe its most recent draw.
                    // Refresh the hovered tile before routing its wheel event.
                    let (target, grip) = if is_primary {
                        (Some(primary), Some(pair.orientation))
                    } else {
                        (self.companion.as_mut(), None)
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
                            self.companion.as_mut()
                        };
                        if let Some(target) = target {
                            let grip = is_primary.then_some(pair.orientation);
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
                    let axis = if drag.basis.orientation == Orientation::Horizontal {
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
        let (Some(pair), Some(tiles), Some(state)) =
            (&self.confirmed, self.tiles, wayland(primary))
        else {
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
        let (at, edge, span) = match pair.orientation {
            Orientation::Horizontal => (cell.column, slot.cell_size.columns, tiles.total.width),
            Orientation::Vertical => (cell.row, slot.cell_size.rows, tiles.total.height),
        };
        if at != edge.saturating_sub(1) || span == 0 {
            return false;
        }
        self.drag = Some(Drag {
            basis: pair.clone(),
            total: span,
            ratio: pair.ratio,
            verified: pair.ratio,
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
    if let Some(pair) = &mut app.pair.saved {
        pair.focus = view;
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
            .command(pair::Command::PairWith(DeskView::Read), DeskView::Write);
        (dir, app)
    }

    fn companion_window() -> WindowId {
        SurfaceTable::new()
            .open_window(
                WindowConfig::new(sway::COMPANION, "Grimoire"),
                PixelSize {
                    width: 640,
                    height: 400,
                },
            )
            .unwrap()
    }

    fn confirm_pair(app: &mut App, tree: FakeTree) -> (Vec<String>, FakeTree) {
        assert!(app.pair.pending);
        let pair = app.pair.saved.clone().unwrap();
        let (result, commands, tree) = run_arrange(tree, Arrange::Pair(pair.clone(), None));
        assert_eq!(result.unwrap().unwrap().focus, pair.focus_slot());
        app.activate_paired_view(pair.focus);
        // Simulate the in-memory confirmation without writing to the data directory.
        app.pair.pending = false;
        (commands, tree)
    }

    #[test]
    fn late_companion_focus_notification_leaves_the_requested_view_focused() {
        for (orientation, ratio) in [(Orientation::Horizontal, 500), (Orientation::Vertical, 600)] {
            let (_dir, mut app) = paired_app();
            let pair = app.pair.saved.as_mut().unwrap();
            pair.orientation = orientation;
            pair.ratio = ratio;
            let mut tree = FakeTree::new(1280, 800);
            // Mapping gave the companion focus. Deliver that notification only
            // after IPC has focused the primary and the desk has confirmed it.
            assert!(tree.apply("[con_id=202] focus"));
            let event = WindowEvent::FocusGained {
                window: companion_window(),
            };
            let (_, tree) = confirm_pair(&mut app, tree);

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
        let (_, mut tree) = confirm_pair(&mut app, FakeTree::new(1280, 800));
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
        let (commands, tree) = confirm_pair(&mut app, tree);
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

        let previous_pair = Pair {
            views: [DeskView::Write, DeskView::Read],
            focus: DeskView::Write,
            orientation: Orientation::Vertical,
            ratio: 600,
            book: Some("deadbeef".into()),
        };
        let (stale_tx, stale_rx) = mpsc::sync_channel(1);
        stale_tx.send(Ok(None)).unwrap();

        // Simulate a desk that was paired on the previous project with an
        // in-flight pair arrangement still completing as the new project loads.
        let mut desk = Desk {
            socket: Some(sock),
            companion: None,
            opening: None,
            flight: Some(Flight {
                pair: Some(previous_pair),
                mode: Mode::Pair,
                preview: false,
                project: old_project,
                result: stale_rx,
            }),
            confirmed: None,
            tiles: None,
            full: None,
            small: false,
            drag: None,
        };

        // First tick switches the desk to Tidal Field Notes, drops the stale
        // flight from the previous project, and stays solo without opening a pair.
        assert!(desk.tick_state(&mut app, |_| true).is_none());
        assert_eq!(app.pair.mode, Mode::Solo);
        assert!(app.pair.saved.is_none());
        assert!(desk.confirmed.is_none());
        assert!(desk.flight.is_none());

        // Emulate `was_paired && app.pair.mode == Mode::Solo` requesting a
        // fullscreen solo arrangement on sway, then tick until it completes.
        app.pair.pending = true;
        assert!(desk.tick_state(&mut app, |_| true).is_none());
        assert!(desk.flight.is_some());

        let deadline = Instant::now() + Duration::from_secs(5);
        while desk.flight.is_some() {
            assert!(Instant::now() < deadline, "solo sway flight timed out");
            assert!(desk.tick_state(&mut app, |_| true).is_none());
            std::thread::sleep(Duration::from_millis(10));
        }

        // Subsequent ticks must stay solo and never request a companion or pair.
        for _ in 0..5 {
            assert!(desk.tick_state(&mut app, |_| true).is_none());
            assert_eq!(app.pair.mode, Mode::Solo);
            assert!(app.pair.saved.is_none());
            assert!(!app.pair.pending);
            assert!(desk.companion.is_none());
            assert!(desk.confirmed.is_none());
            assert!(desk.flight.is_none());
        }

        server.join().unwrap();
        let sent = commands.lock().unwrap();
        assert_eq!(*sent, vec!["[con_id=10] fullscreen enable"]);
    }
}
