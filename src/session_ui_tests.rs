use super::*;
use crate::app::shell::{Category, Panel, Route};

fn open_panel(desk: &mut Desk, panel: Panel) {
    desk.app
        .open_settings_at(&[Route::Category(Category::System), Route::Panel(panel)]);
    desk.draw();
}

fn display_page(tag: &str) -> Desk {
    let mut desk = Desk::open(book(tag, true), 100, 30);
    desk.app.deck.simulate();
    open_panel(&mut desk, Panel::Display);
    desk
}

#[test]
#[cfg(feature = "test-driver")]
fn locking_is_not_advertised_as_an_action_during_a_pending_system_request() {
    let mut desk = display_page("pending-lock-action");
    desk.app.deck.lock_available = true;
    open_panel(&mut desk, Panel::Power);
    let (_, rows) = crate::app::shell::driver_page(&desk.app);
    let lock = rows
        .iter()
        .position(|(name, _)| name.starts_with("Lock writing session"))
        .unwrap();
    desk.app.deck.shell.nav.select(lock, rows.len());
    desk.app.deck.busy = true;
    let (_, rows) = crate::app::shell::driver_page(&desk.app);
    let (_, available) = rows
        .iter()
        .find(|(name, _)| name.starts_with("Lock writing session"))
        .unwrap();
    assert!(!available, "the request guard refuses a lock while busy");
    desk.draw();
    assert_eq!(desk.app.deck.shell.nav.selected(), lock);
    assert!(desk.shows("Lock writing session · waiting"));
    desk.app.request_console_lock();
    assert!(!desk.app.deck.lock_requested);
    desk.app.deck.busy = false;
    let (_, rows) = crate::app::shell::driver_page(&desk.app);
    assert!(
        rows.iter()
            .any(|(name, available)| name == "Lock writing session" && *available)
    );
    desk.app.request_console_lock();
    assert!(desk.app.deck.lock_requested);
}

#[test]
fn the_writer_adapts_the_console_theme_without_changing_saved_rgb_colours() {
    use ratatui::style::Color;
    let mut desk = display_page("writer-console-theme");
    desk.app.theme.accent = Color::Rgb(13, 199, 80);
    let saved = crate::theme::to_config(&desk.app.theme);
    let ansi = desk.app.theme.for_console().accent;
    assert_ne!(ansi, desk.app.theme.accent);
    for console in [true, false] {
        desk.app.linux_console = console;
        desk.draw();
        let cells = &desk.term.backend().buffer().content;
        let wanted = if console { ansi } else { desk.app.theme.accent };
        assert!(cells.iter().any(|cell| cell.fg == wanted), "{wanted:?}");
        if console {
            assert!(!cells.iter().any(|cell| cell.fg == desk.app.theme.accent));
        }
        assert_eq!(crate::theme::to_config(&desk.app.theme), saved);
    }
}

#[test]
fn the_graphical_session_is_offered_only_when_it_can_start() {
    let desk = display_page("session-not-offered");
    assert!(!desk.shows("Graphical session"));
}

#[test]
fn turning_the_graphical_session_on_and_off_saves_the_choice() {
    let mut desk = display_page("session-toggle");
    let settings = desk.root.join("home/.config/wros/session.json");
    desk.app.deck.session_settings = Some(settings.clone());
    desk.draw();
    assert!(desk.shows("Graphical session: off · from the next login"));

    desk.choose("Graphical session: off");
    assert!(crate::session::graphical_chosen(&settings));
    assert_eq!(
        desk.app.deck.shell.notices.latest(),
        Some("Graphical session on. It starts at your next login.")
    );
    assert!(desk.shows("Graphical session: on"));

    desk.choose("Graphical session: on");
    assert!(!crate::session::graphical_chosen(&settings));
    assert!(desk.shows("Graphical session: off"));
}

#[test]
fn the_graphical_session_offers_warmth_when_this_build_has_its_compositor_client() {
    let mut desk = display_page("session-graphical");
    desk.app.deck.graphical_session = true;
    desk.draw();
    if cfg!(all(target_os = "linux", feature = "compositor-warmth")) {
        desk.choose("Warm screen · blue light filter");
        wait_system(&mut desk);
        desk.draw();
        assert!(desk.shows("Preview choice · keep within 15 seconds"));
    } else {
        assert!(desk.shows("Warm screen · unavailable in this build"));
    }
    open_panel(&mut desk, Panel::Power);
    assert!(desk.shows("Lock and sleep · not in the graphical session yet"));
}

fn wait_system(desk: &mut Desk) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while desk.app.deck.busy && std::time::Instant::now() < end {
        desk.app.tick_deck();
        std::thread::yield_now();
    }
    assert!(!desk.app.deck.busy);
    desk.draw();
}

#[test]
fn the_start_screen_choice_is_read_from_the_helper_and_can_be_changed_both_ways() {
    let mut desk = display_page("start-screen");
    wait_system(&mut desk);
    assert!(!desk.shows("Start screen:"));
    desk.app.deck.boot_settings_available = true;
    open_panel(&mut desk, Panel::Display);
    wait_system(&mut desk);
    assert!(desk.shows("Start screen: plain text"));
    desk.choose("Start screen: plain text");
    wait_system(&mut desk);
    assert!(desk.shows("Start screen: WrOS"));
    assert!(desk.shows("Preparing the start screen"));
    desk.choose("Start screen: WrOS");
    wait_system(&mut desk);
    assert!(desk.shows("Start screen: plain text"));
}

#[test]
fn accepted_themes_reach_the_start_screen_after_another_system_request_finishes() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, Reply, Request, Simulated};
    struct Capture(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Capture {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    let mut desk = display_page("start-screen-theme");
    wait_system(&mut desk);
    let calls = Arc::new(Mutex::new(Vec::new()));
    desk.app
        .deck
        .use_test_backend(Box::new(Capture(calls.clone(), Simulated::laptop())));
    desk.app.deck.boot_settings_available = true;
    desk.app.deck.request(Request::Refresh);
    desk.app
        .run_action(crate::palette::Action::Theme("Nord".into()));
    desk.app
        .run_action(crate::palette::Action::Theme("Dracula".into()));
    wait_system(&mut desk);
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls
            .iter()
            .filter(|r| matches!(r, Request::BootTheme(_)))
            .count(),
        1
    );
    assert!(
        calls.contains(&Request::BootTheme(wros_shell::tile_colours::boot_config(
            &desk.app.theme
        )))
    );
    assert_eq!(desk.app.theme.name, "Dracula");
}

#[test]
fn a_failed_start_screen_change_keeps_the_last_confirmed_choice() {
    let mut desk = display_page("start-screen-refused");
    wait_system(&mut desk);
    desk.app.deck.boot_settings_available = true;
    open_panel(&mut desk, Panel::Display);
    wait_system(&mut desk);
    let mut backend = wros_sys::Simulated::laptop();
    backend.fail_next = true;
    desk.app.deck.use_test_backend(Box::new(backend));
    desk.choose("Start screen: plain text");
    wait_system(&mut desk);
    assert!(desk.shows("Start screen: plain text"));
    assert!(
        desk.app
            .deck
            .note
            .contains("Couldn't change the start screen")
    );
}

#[test]
fn a_failed_boot_image_can_be_prepared_again_without_changing_the_choice() {
    let mut desk = display_page("start-screen-retry");
    wait_system(&mut desk);
    desk.app.deck.boot_settings_available = true;
    desk.app.deck.boot_status = Some(wros_sys::boot::Status {
        enabled: true,
        failed: true,
        ..Default::default()
    });
    desk.draw();
    desk.choose("Prepare the start screen again");
    wait_system(&mut desk);
    assert!(desk.shows("Start screen: WrOS"));
    assert!(desk.shows("Preparing the start screen"));
}

#[test]
fn an_existing_theme_is_carried_to_the_start_screen_once_after_an_update() {
    let mut desk = display_page("start-screen-existing-theme");
    wait_system(&mut desk);
    desk.app.deck.boot_settings_available = true;
    let path = desk.root.join("boot-theme.toml");
    desk.app.sync_boot_theme_if_changed(&path);
    desk.app.tick_deck();
    wait_system(&mut desk);
    assert!(desk.app.deck.boot_status.as_ref().unwrap().pending);
    fs::write(
        &path,
        wros_shell::tile_colours::boot_config(&desk.app.theme),
    )
    .unwrap();
    desk.app.sync_boot_theme_if_changed(&path);
    desk.app.tick_deck();
    assert!(
        !desk.app.deck.busy,
        "the same theme does not queue another rebuild"
    );
}

#[test]
fn daylight_slate_paints_canvas_and_surface_and_never_syncs_to_boot_theme() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, Reply, Request, Simulated};
    struct Capture(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Capture {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }

    let mut desk = Desk::open(book("daylight-slate-ui", true), 120, 35);
    desk.app.deck.simulate();
    wait_system(&mut desk);
    let calls = Arc::new(Mutex::new(Vec::new()));
    desk.app
        .deck
        .use_test_backend(Box::new(Capture(calls.clone(), Simulated::laptop())));
    desk.app.deck.boot_settings_available = true;
    let boot_theme_count = || {
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|r| matches!(r, Request::BootTheme(_)))
            .count()
    };

    // F9 opens Themes; Down moves from Grimoire to Daylight Slate; Enter keeps it.
    desk.key(KeyCode::F(9));
    desk.key(KeyCode::Down);
    assert_eq!(desk.app.theme.name, "Daylight Slate");
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.theme.name, "Daylight Slate");
    desk.app.tick_deck();
    wait_system(&mut desk);
    assert_eq!(
        boot_theme_count(),
        0,
        "choosing Daylight Slate must not send Request::BootTheme"
    );

    // Startup boot-theme sync also skips Daylight Slate.
    let path = desk.root.join("boot-theme.toml");
    desk.app.sync_boot_theme_if_changed(&path);
    desk.app.tick_deck();
    wait_system(&mut desk);
    assert_eq!(
        boot_theme_count(),
        0,
        "startup boot-theme sync must leave boot, sign-in and lock dark"
    );

    // Rendered frame paints #f2f5f3 on the writing canvas and #e6ece8 on bars and panels.
    let canvas = ratatui::style::Color::Rgb(0xf2, 0xf5, 0xf3);
    let surface = ratatui::style::Color::Rgb(0xe6, 0xec, 0xe8);
    desk.draw();
    let buf = desk.term.backend().buffer();
    let prose = desk.app.rect_prose;
    assert_eq!(
        buf[(prose.x + 2, prose.y + 1)].bg,
        canvas,
        "writing canvas should use Daylight Slate background #f2f5f3"
    );
    assert_eq!(
        buf[(60, 0)].bg,
        surface,
        "top bar should use Daylight Slate surface #e6ece8"
    );
    let tree = desk.app.rect_tree;
    assert_eq!(
        buf[(tree.x, tree.y)].bg,
        surface,
        "sidebar panel should use Daylight Slate surface #e6ece8"
    );

    // Positive control: an eligible dark theme change sends Request::BootTheme once.
    desk.app
        .run_action(crate::palette::Action::Theme("Nord".into()));
    desk.app.tick_deck();
    wait_system(&mut desk);
    assert_eq!(
        boot_theme_count(),
        1,
        "dark-theme positive control must record one Request::BootTheme"
    );
    assert!(calls.lock().unwrap().contains(&Request::BootTheme(
        wros_shell::tile_colours::boot_config(&desk.app.theme)
    )));
}
