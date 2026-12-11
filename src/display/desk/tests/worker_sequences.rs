use super::*;
use crate::app::outline::DeskView::{Outline, Read, Study, Write};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::SyncSender;
use wros_wayland::Modifiers;

const LAPTOP: &str = "eDP-1:1280x800";
const DOCK: &str = "HDMI-1:1920x1080";
const OTHER: &str = "DP-1:1600x900";

#[derive(Debug, PartialEq, Eq)]
enum Start {
    Query(DiscoveryPurpose),
    Arrange(Layout, Option<usize>),
    Solo,
}

#[derive(Default)]
pub(in crate::display::desk) struct Workers {
    starts: Vec<Start>,
    discoveries: VecDeque<SyncSender<io::Result<String>>>,
    arrangements: VecDeque<SyncSender<io::Result<Option<Tiles>>>>,
    fail_next_spawn: bool,
    pub(in crate::display::desk) mapped_companions: usize,
}

impl Workers {
    pub(in crate::display::desk) fn discover(
        &mut self,
        purpose: DiscoveryPurpose,
    ) -> io::Result<Receiver<io::Result<String>>> {
        self.starts.push(Start::Query(purpose));
        spawn(&mut self.discoveries, &mut self.fail_next_spawn)
    }

    pub(in crate::display::desk) fn arrange(
        &mut self,
        request: Arrange,
    ) -> io::Result<Receiver<io::Result<Option<Tiles>>>> {
        self.starts.push(match request {
            Arrange::Layout(layout, fullscreen) => Start::Arrange(layout, fullscreen),
            Arrange::Solo => Start::Solo,
        });
        spawn(&mut self.arrangements, &mut self.fail_next_spawn)
    }
}

fn spawn<T>(
    senders: &mut VecDeque<SyncSender<io::Result<T>>>,
    fail_next_spawn: &mut bool,
) -> io::Result<Receiver<io::Result<T>>> {
    if std::mem::take(fail_next_spawn) {
        return Err(io::Error::other("worker did not spawn"));
    }
    let (send, result) = mpsc::sync_channel(1);
    senders.push_back(send);
    Ok(result)
}

fn desk_at(root: &Path) -> Desk {
    Desk {
        socket: Some(root.join("controlled-sway.sock")),
        test_workers: Some(Workers::default()),
        ..Desk::default()
    }
}

fn workers(desk: &mut Desk) -> &mut Workers {
    desk.test_workers.as_mut().unwrap()
}

fn starts(desk: &mut Desk, expected: &[Start], after: &str) {
    assert_eq!(
        std::mem::take(&mut workers(desk).starts),
        expected,
        "{after}"
    );
    assert_eq!(
        desk.operations.flight().map(|op| op.ticket),
        desk.arrangement_worker.as_ref().map(|worker| worker.ticket),
        "{after}"
    );
    assert_eq!(
        desk.operations.discovery().map(|op| op.ticket),
        desk.discovery_worker.as_ref().map(|worker| worker.ticket),
        "{after}"
    );
}

fn app_at(root: &Path, data: &Path) -> App {
    let mut app = App::with(
        Project::load(root).unwrap(),
        Setup {
            music: Default::default(),
            theme: crate::theme::default_theme(),
            settings: Default::default(),
            background: false,
        },
    )
    .unwrap();
    app.commonplace
        .set_paths(data.join("library"), data.join("cache"));
    app.commonplace.set_epub_data_dir(data.join("profile"));
    app.pair.set_record_dir(data.join("profile"));
    app.pair.available = true;
    app
}

fn singleton(view: DeskView) -> Layout {
    Layout {
        root: Node::leaf(view),
        focus: view,
        book: None,
    }
}

fn tiles(setup: &str, count: u32, focus: usize) -> Option<Tiles> {
    let (output, size) = setup.split_once(':').unwrap();
    let (width, height) = size.split_once('x').unwrap();
    let (width, height) = (width.parse::<u32>().unwrap(), height.parse().unwrap());
    let slot_width = width / count;
    Some(Tiles {
        slots: (0..count)
            .map(|slot| sway::Rect {
                x: (slot * slot_width) as i32,
                y: 0,
                width: slot_width,
                height,
            })
            .collect(),
        total: sway::Rect {
            x: 0,
            y: 0,
            width,
            height,
        },
        focus,
        outputs: vec![(output.into(), width, height)],
    })
}

fn records(data: &Path) -> Vec<Vec<u8>> {
    let path = data.join("profile/desk-layouts");
    if !path.exists() {
        return Vec::new();
    }
    let mut bytes: Vec<_> = std::fs::read_dir(path)
        .unwrap()
        .map(|file| std::fs::read(file.unwrap().path()).unwrap())
        .collect();
    bytes.sort();
    bytes
}

#[test]
fn new_project_discovers_and_loads_before_the_old_mutation_drains() {
    // B's discovery can finish before, with, or after A's reply becomes
    // available. While the first discovery gate waits, ownership stays with A.
    for old_reply_tick in 0..3 {
        let (a_dir, mut a) = paired_app();
        let (b_dir, mut seed) = paired_app();
        seed.pair.use_project(&seed.project.root, DOCK.into());
        let initial = singleton(Read);
        seed.pair.saved = Some(initial.clone());
        seed.pair.confirmation().unwrap();
        let b_record = records(b_dir.path());
        assert_eq!(b_record.len(), 1);
        drop(seed);
        let mut b = app_at(b_dir.path(), b_dir.path());

        let mut desk = desk_at(a_dir.path());
        desk.load_project(&mut a, LAPTOP.into()).unwrap();
        a.pair.pending = true;
        assert!(desk.tick_state(&mut a).is_none());
        starts(&mut desk, &[Start::Solo], "submit A");
        let a_ticket = desk.operations.flight().unwrap().ticket;
        let mut a_reply = workers(&mut desk).arrangements.pop_front();

        assert!(desk.tick_state(&mut b).is_none());
        starts(
            &mut desk,
            &[Start::Query(DiscoveryPurpose::Project)],
            "start B discovery",
        );
        let b_reply = workers(&mut desk).discoveries.pop_front().unwrap();
        assert!(!b.pair.project_is(&b.project.root));
        for tick in 0..3 {
            if tick == 2 {
                b.pair.pending = true;
            }
            if tick == 2 && old_reply_tick == 2 {
                assert!(desk.tick_state(&mut b).is_none());
                starts(
                    &mut desk,
                    &[],
                    "B requests placement while A's receiver is empty",
                );
                assert!(desk.submit(&b, Some(initial.clone()), false, None).is_err());
                starts(
                    &mut desk,
                    &[],
                    "reject a second arrangement while A owns the slot",
                );
            }
            if tick == old_reply_tick {
                a_reply
                    .take()
                    .unwrap()
                    .send(Ok(tiles(OTHER, 1, 0)))
                    .unwrap();
            }
            if tick == 1 {
                b_reply.send(Ok(DOCK.into())).unwrap();
            }
            assert!(desk.tick_state(&mut b).is_none());
            starts(
                &mut desk,
                if tick == 2 { &[Start::Solo] } else { &[] },
                "poll project and arrangement at their existing gates",
            );
            if tick == 0 || tick == 1 && old_reply_tick == 2 {
                assert_eq!(desk.operations.flight().unwrap().ticket, a_ticket);
            }
            assert_eq!(b.pair.project_is(&b.project.root), tick > 0);
            if tick > 0 {
                assert_eq!(b.pair.setup_key, DOCK);
                assert_eq!(b.desk_view, Read);
                assert_eq!(b.pair.saved.as_ref(), Some(&initial));
            }
            assert!(desk.tiles.is_none(), "A's reply cannot install geometry");
            assert!(desk.confirmed_solo.is_none());
            assert!(b.msg.is_empty());
            assert_eq!(
                records(b_dir.path()),
                b_record,
                "no record write before B confirms"
            );
            assert!(records(a_dir.path()).is_empty());
        }
        assert_ne!(desk.operations.flight().unwrap().ticket, a_ticket);
        let b_arranged = workers(&mut desk).arrangements.pop_front().unwrap();
        let book = "f".repeat(64);
        b.pair.remember_book(Some(book.clone()));
        b_arranged.send(Ok(tiles(DOCK, 1, 0))).unwrap();
        assert!(desk.tick_state(&mut b).is_none());
        starts(&mut desk, &[], "confirm B and persist its newer book hash");
        assert!(desk.operations.flight().is_none());
        assert_eq!(desk.confirmed_solo, Some(Read));
        assert!(!b.pair.pending);
        assert!(!b.pair.book_save_pending);
        assert_ne!(records(b_dir.path()), b_record);
        let mut reopened = layout::State::default();
        reopened.set_record_dir(b_dir.path().join("profile"));
        reopened.use_project(&b.project.root, DOCK.into());
        assert_eq!(reopened.saved.unwrap().book, Some(book));
        assert!(desk.tick_state(&mut b).is_none());
        starts(&mut desk, &[], "settled tick");
    }
}

#[test]
fn returning_to_the_same_path_and_key_does_not_revive_an_old_arrangement() {
    for replace_app in [false, true] {
        let (dir, mut a) = paired_app();
        let mut desk = desk_at(dir.path());
        desk.load_project(&mut a, LAPTOP.into()).unwrap();
        let before = a.pair.context_id();
        a.pair.pending = true;
        assert!(desk.tick_state(&mut a).is_none());
        starts(&mut desk, &[Start::Solo], "start A");
        let a_reply = workers(&mut desk).arrangements.pop_front().unwrap();
        let a_ticket = desk.operations.flight().unwrap().ticket;

        if replace_app {
            let (_b_dir, mut b) = paired_app();
            desk.load_project(&mut b, DOCK.into()).unwrap();
            a = app_at(dir.path(), &dir.path().join("returned"));
        } else {
            desk.load_project(&mut a, DOCK.into()).unwrap();
        }
        desk.load_project(&mut a, LAPTOP.into()).unwrap();
        assert_ne!(
            a.pair.context_id(),
            before,
            "A → B → A, replace_app={replace_app}"
        );
        assert_eq!(desk.operations.flight().unwrap().ticket, a_ticket);
        a_reply.send(Ok(tiles(OTHER, 1, 0))).unwrap();
        assert!(desk.tick_state(&mut a).is_none());
        starts(&mut desk, &[], "drain A's old reply");
        assert_eq!(a.pair.setup_key, LAPTOP);
        assert!(desk.tiles.is_none());
        assert!(desk.operations.flight().is_none());
        assert!(records(dir.path()).is_empty());
        assert!(records(&dir.path().join("returned")).is_empty());
    }
}

#[test]
fn retired_or_obsolete_discovery_cannot_consume_a_live_edit() {
    for replace_app in [false, true] {
        let (dir, mut app) = paired_app();
        let mut desk = desk_at(dir.path());
        desk.load_project(&mut app, LAPTOP.into()).unwrap();
        app.pair
            .queue_screen_edit(layout::Command::OpenBelow(Outline), Write);
        assert!(desk.tick_state(&mut app).is_none());
        starts(
            &mut desk,
            &[Start::Query(DiscoveryPurpose::Edit)],
            "start old edit",
        );
        let obsolete = workers(&mut desk).discoveries.pop_front().unwrap();
        let obsolete_ticket = desk.operations.discovery().unwrap().ticket;
        if replace_app {
            app = app_at(dir.path(), &dir.path().join("returned"));
        } else {
            desk.load_project(&mut app, DOCK.into()).unwrap();
        }
        desk.load_project(&mut app, LAPTOP.into()).unwrap();
        app.pair.edits_waiting_for_screens.clear();
        app.pair
            .queue_screen_edit(layout::Command::OpenBeside(Read), Write);
        let queued = app.pair.edits_waiting_for_screens.clone();
        obsolete.send(Ok(OTHER.into())).unwrap();
        assert!(desk.tick_state(&mut app).is_none());
        starts(
            &mut desk,
            &[Start::Query(DiscoveryPurpose::Edit)],
            "replace old edit query",
        );
        assert_eq!(app.pair.setup_key, LAPTOP);
        assert_eq!(app.pair.edits_waiting_for_screens, queued);
        assert!(app.pair.saved.is_none());

        let abandoned = workers(&mut desk).discoveries.pop_front().unwrap();
        let abandoned_ticket = desk.operations.discovery().unwrap().ticket;
        desk.abandon_discovery();
        starts(&mut desk, &[], "retire read-only receiver");
        assert!(!desk.checking_screens());
        assert!(desk.tick_state(&mut app).is_none());
        starts(
            &mut desk,
            &[Start::Query(DiscoveryPurpose::Edit)],
            "start fresh edit query",
        );
        assert!(abandoned.send(Ok(DOCK.into())).is_err());
        assert!(
            desk.operations
                .complete_discovery(abandoned_ticket)
                .is_none()
        );
        assert!(
            desk.operations
                .complete_discovery(obsolete_ticket)
                .is_none()
        );
        assert_eq!(app.pair.edits_waiting_for_screens, queued);
        workers(&mut desk)
            .discoveries
            .pop_front()
            .unwrap()
            .send(Ok(LAPTOP.into()))
            .unwrap();
        let applied = desk.tick_state(&mut app).unwrap();
        starts(&mut desk, &[], "replay the live edit exactly once");
        assert_eq!(applied.views(), [Write, Read]);
        assert_eq!(applied.focus, Write);
        assert_eq!(app.desk_view, Write);
        assert!(app.pair.edits_waiting_for_screens.is_empty());
        assert!(!desk.checking_screens());
        assert!(records(dir.path()).is_empty());
        assert!(records(&dir.path().join("returned")).is_empty());
    }
}

#[test]
fn obsolete_restore_reply_requires_a_fresh_observation() {
    let (dir, mut app) = paired_app();
    let mut desk = desk_at(dir.path());
    desk.load_project(&mut app, LAPTOP.into()).unwrap();
    desk.pending_setup = Some(PendingSetup::new(app.project.root.clone(), DOCK.into()));
    assert!(desk.tick_state(&mut app).is_none());
    starts(
        &mut desk,
        &[Start::Query(DiscoveryPurpose::Restore)],
        "start Restore",
    );
    let old_reply = workers(&mut desk).discoveries.pop_front().unwrap();
    let old_ticket = desk.operations.discovery().unwrap().ticket;

    desk.load_project(&mut app, OTHER.into()).unwrap();
    desk.load_project(&mut app, LAPTOP.into()).unwrap();
    old_reply.send(Ok(DOCK.into())).unwrap();
    assert!(desk.tick_state(&mut app).is_none());
    starts(
        &mut desk,
        &[Start::Query(DiscoveryPurpose::Restore)],
        "ignore old Restore and requery",
    );
    assert_eq!(app.pair.setup_key, LAPTOP);
    assert_ne!(desk.operations.discovery().unwrap().ticket, old_ticket);
    assert_eq!(desk.pending_setup.as_ref().unwrap().failures, 0);
    assert!(desk.tiles.is_none());
    assert!(app.msg.is_empty());

    workers(&mut desk)
        .discoveries
        .pop_front()
        .unwrap()
        .send(Ok(OTHER.into()))
        .unwrap();
    assert!(desk.tick_state(&mut app).is_none());
    starts(&mut desk, &[], "fresh Restore selects the reported setup");
    assert_eq!(app.pair.setup_key, OTHER);
    assert!(desk.pending_setup.is_none());
    assert!(!desk.checking_screens());
    assert!(records(dir.path()).is_empty());
}

#[test]
fn tickets_cannot_complete_the_other_worker_in_any_reply_order() {
    // Exhaust the six interleavings of wrong → correct replies for each slot.
    for flight_wrong in 0..3 {
        for flight_right in flight_wrong + 1..4 {
            let project = PathBuf::from("project");
            let id = layout::ContextId::default();
            let context = || WorkerContext::new(id, project.clone(), String::new());
            let mut operations = Operations::default();
            let flight = operations.start_flight(
                context(),
                Flight {
                    layout: None,
                    mode: Mode::Solo,
                    preview: false,
                    solo_rollback: None,
                },
            );
            let query = operations.start_discovery(context(), DiscoveryPurpose::Project);
            let mut query_wrong = true;
            let mut live_query = Some(query);
            let mut live_flight = Some(flight);
            let mut trace = Vec::new();
            for step in 0..4 {
                if step == flight_wrong {
                    trace.push("query ticket delivered to arrangement slot");
                    assert!(operations.complete_flight(query).is_none(), "{trace:?}");
                } else if step == flight_right {
                    trace.push("arrangement completes");
                    let completed = operations.complete_flight(flight).unwrap();
                    assert_eq!(completed.ticket, flight, "{trace:?}");
                    assert_eq!(completed.request.mode, Mode::Solo, "{trace:?}");
                    live_flight = None;
                } else if query_wrong {
                    trace.push("arrangement ticket delivered to query slot");
                    assert!(operations.complete_discovery(flight).is_none(), "{trace:?}");
                    query_wrong = false;
                } else {
                    trace.push("query completes");
                    let completed = operations.complete_discovery(query).unwrap();
                    assert_eq!(completed.ticket, query, "{trace:?}");
                    assert_eq!(completed.request, DiscoveryPurpose::Project, "{trace:?}");
                    assert!(completed.context.matches(id, &project, ""));
                    assert!(
                        !completed
                            .context
                            .matches(id, &project, layout::DEFAULT_SETUP)
                    );
                    live_query = None;
                }
                assert_eq!(
                    operations.flight().map(|op| op.ticket),
                    live_flight,
                    "{trace:?}"
                );
                assert_eq!(
                    operations.discovery().map(|op| op.ticket),
                    live_query,
                    "{trace:?}"
                );
            }
        }
    }
}

#[test]
fn spawn_failure_and_disconnect_keep_the_existing_fallbacks() {
    for disconnect in [false, true] {
        let (dir, mut app) = paired_app();
        let mut desk = desk_at(dir.path());
        workers(&mut desk).fail_next_spawn = !disconnect;
        assert!(desk.tick_state(&mut app).is_none());
        starts(
            &mut desk,
            &[Start::Query(DiscoveryPurpose::Project)],
            "start Project",
        );
        assert_eq!(desk.checking_screens(), disconnect);
        if disconnect {
            assert!(!app.pair.project_is(&app.project.root));
            drop(workers(&mut desk).discoveries.pop_front().unwrap());
            assert!(desk.tick_state(&mut app).is_none());
            starts(
                &mut desk,
                &[],
                "Project disconnect falls back without another query",
            );
        }
        assert_eq!(app.pair.setup_key, layout::DEFAULT_SETUP);
        assert!(app.msg.is_empty());
        assert!(desk.tiles.is_none());
        assert!(!desk.checking_screens());

        app.pair
            .queue_screen_edit(layout::Command::OpenBeside(Read), Write);
        workers(&mut desk).fail_next_spawn = !disconnect;
        assert!(desk.tick_state(&mut app).is_none());
        starts(
            &mut desk,
            &[Start::Query(DiscoveryPurpose::Edit)],
            "start Edit",
        );
        if disconnect {
            assert_eq!(app.pair.edits_waiting_for_screens.len(), 1);
            drop(workers(&mut desk).discoveries.pop_front().unwrap());
            assert!(desk.tick_state(&mut app).is_none());
            starts(&mut desk, &[], "Edit disconnect clears the queue");
        }
        assert_eq!(app.msg, "Could not check the connected screens. Try again.");
        assert!(app.pair.edits_waiting_for_screens.is_empty());
        assert!(!desk.checking_screens());

        desk.load_project(&mut app, LAPTOP.into()).unwrap();
        app.pair.pending = true;
        workers(&mut desk).fail_next_spawn = !disconnect;
        assert!(desk.tick_state(&mut app).is_none());
        starts(&mut desk, &[Start::Solo], "start temporary Solo");
        assert_eq!(desk.operations.flight().is_some(), disconnect);
        if disconnect {
            drop(workers(&mut desk).arrangements.pop_front().unwrap());
            assert!(desk.tick_state(&mut app).is_none());
            starts(
                &mut desk,
                &[],
                "Solo disconnect releases the mutation without resubmitting",
            );
            assert_eq!(app.msg, layout::UNAVAILABLE);
            assert!(!app.pair.pending);
        } else {
            assert_eq!(app.msg, "Could not check the connected screens. Try again.");
            assert!(app.pair.pending);
            assert!(desk.tick_state(&mut app).is_none());
            starts(
                &mut desk,
                &[Start::Solo],
                "next tick retries after a Solo spawn failure",
            );
            workers(&mut desk)
                .arrangements
                .pop_front()
                .unwrap()
                .send(Ok(tiles(LAPTOP, 1, 0)))
                .unwrap();
            assert!(desk.tick_state(&mut app).is_none());
            starts(&mut desk, &[], "confirm the retried Solo arrangement");
            assert!(desk.tiles.is_some());
            assert!(!app.pair.pending);
        }
        assert!(desk.operations.flight().is_none());
        assert!(records(dir.path()).is_empty());
    }
}

#[test]
fn older_reply_during_modal_focus_preserves_two_cycles_and_the_latest_hash() {
    let (dir, mut app) = paired_app();
    let mut desk = desk_at(dir.path());
    desk.load_project(&mut app, LAPTOP.into()).unwrap();
    app.pair.saved = Some(Layout::pair(Write, Read));
    app.pair.mode = Mode::Pair;
    app.pair.command(layout::Command::OpenBeside(Study), Read);
    app.prepare_paired_view(Study).unwrap();
    app.pair.saved.as_mut().unwrap().focus = Write;
    app.pair.confirmation().unwrap();
    let old_record = records(dir.path());
    let applied = app.pair.saved.clone().unwrap();
    desk.confirmed = Some(applied.clone());
    workers(&mut desk).mapped_companions = 2;

    let before = worker_context(&app);
    assert!(!app.pair.use_project(&app.project.root, LAPTOP.into()));
    assert!(current_context(&before, &app));
    app.pair.pending = true;
    let target = desk.tick_state(&mut app).unwrap();
    desk.submit(&app, Some(target), false, None).unwrap();
    starts(
        &mut desk,
        &[Start::Arrange(applied.clone(), None)],
        "start old Write placement",
    );
    let reply = workers(&mut desk).arrangements.pop_front().unwrap();

    let window = companion_window();
    let key = |keysym, modifiers| WindowEvent::Key {
        window,
        keysym,
        text: None,
        modifiers,
        pressed: true,
    };
    let cycle = key(
        0xff09,
        Modifiers {
            ctrl: true,
            alt: true,
            ..Modifiers::default()
        },
    );
    let send_cycle = |app: &mut App| {
        let forwarded = if app.desk_view == Write {
            forward_view_input(app, Write, &cycle, InputRoute::Active)
        } else {
            activate_view_from_input(app, Write, &cycle)
                .then(|| wros_wayland::to_crossterm_event(&cycle))
                .flatten()
        };
        let Some(Event::Key(key)) = forwarded else {
            panic!("cycle from Write was not forwarded")
        };
        crate::route_key(app, key, &mut false);
    };
    send_cycle(&mut app);
    assert_eq!(app.desk_view, Read);
    assert_eq!(app.pair.saved.as_ref().unwrap().focus, Read);
    let modifier = key(0xffe3, Modifiers::default());
    assert!(!activate_view_from_input(&mut app, Write, &modifier));
    assert_eq!(app.desk_view, Read);
    let book = "a".repeat(64);
    app.pair.remember_book(Some(book.clone()));
    assert!(current_context(&before, &app));

    app.overlay = Overlay::Scratchpad;
    assert_eq!(
        forward_view_input(
            &mut app,
            Write,
            &WindowEvent::FocusGained { window },
            InputRoute::Companion
        ),
        None
    );
    assert!(app.pair.pending);
    reply.send(Ok(tiles(LAPTOP, 3, 0))).unwrap();
    let target = desk.tick_state(&mut app).unwrap();
    starts(&mut desk, &[], "accept physical Write reply behind modal");
    assert_eq!(desk.confirmed, Some(applied));
    assert_eq!(desk.tiles.as_ref().unwrap().focus, 0);
    assert_eq!(target.focus, Read);
    assert_eq!(app.desk_view, Read);
    assert_eq!(app.overlay, Overlay::Scratchpad);
    assert!(app.pair.pending);
    assert!(app.pair.book_save_pending);
    assert_eq!(records(dir.path()), old_record);

    app.overlay = Overlay::None;
    send_cycle(&mut app);
    assert_eq!(
        app.desk_view, Study,
        "cycle from Write after older reply and modal dismissal"
    );
    let target = desk.tick_state(&mut app).unwrap();
    assert_eq!(target.focus, Study);
    assert_eq!(target.book.as_ref(), Some(&book));
    desk.submit(&app, Some(target.clone()), false, None)
        .unwrap();
    starts(
        &mut desk,
        &[Start::Arrange(target.clone(), None)],
        "submit current Study placement",
    );
    workers(&mut desk)
        .arrangements
        .pop_front()
        .unwrap()
        .send(Ok(tiles(LAPTOP, 3, 2)))
        .unwrap();
    assert_eq!(desk.tick_state(&mut app), Some(target.clone()));
    starts(&mut desk, &[], "confirm Study and the latest book");
    assert_eq!(desk.confirmed, Some(target));
    assert!(!app.pair.pending);
    assert!(!app.pair.book_save_pending);
    assert_ne!(records(dir.path()), old_record);
}
