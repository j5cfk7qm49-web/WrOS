use super::*;
use crate::app::{
    shell::{Category, Route},
    wros::Page,
};
use grimoire_core::documents::Pane;

/// Walks to a Settings page the way a writer does, choosing each group by name along
/// the menu map's path. `panel` is the page's place in the rc8 System list, which
/// these tests were written against.
fn system_panel(desk: &mut Desk, panel: usize) {
    use crate::app::shell::{Panel, page_label, path_to};
    let page = [
        Panel::Network,
        Panel::Display,
        Panel::Power,
        Panel::Storage,
        Panel::DateTime,
        Panel::Updates,
        Panel::Recovery,
    ][panel];
    desk.app.open_settings();
    desk.draw();
    for route in path_to(Route::Panel(page)) {
        desk.key(KeyCode::Home);
        desk.choose(page_label(route));
    }
}

fn close_settings(desk: &mut Desk) {
    for _ in 0..3 {
        desk.key(KeyCode::Esc);
    }
    assert_eq!(desk.app.overlay, Overlay::None);
}

// Run Config::load/save against a private home, as the shelf tests do.
fn music_test_home(name: &str) -> bool {
    if std::env::var_os("GRIMOIRE_MUSIC_TEST").is_some() {
        return true;
    }
    let home = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("ui_tests::shell_ui_tests::{name}"),
            "--nocapture",
        ])
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .env("GRIMOIRE_MUSIC_TEST", "1")
        .env_remove("USER")
        .env_remove("http_proxy")
        .env_remove("HTTP_PROXY")
        .env_remove("https_proxy")
        .env_remove("HTTPS_PROXY")
        .env_remove("all_proxy")
        .env_remove("ALL_PROXY")
        .output()
        .unwrap();
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("1 passed"),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    false
}

fn music_page(desk: &mut Desk) {
    desk.app.open_settings();
    desk.draw();
    desk.choose("Music");
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Category(Category::Music)
    );
    desk.choose("Music");
    assert_eq!(desk.app.deck.shell.nav.current(), Route::MusicPage);
}

fn music_server_desk(tag: &str, cfg: music::Config) -> Desk {
    cfg.save().unwrap();
    let mut desk = Desk::open(book(tag, true), 100, 30);
    desk.app.music = music::Music::spawn(cfg);
    music_page(&mut desk);
    desk
}

fn wait_music_setup(desk: &mut Desk) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.shell.nav.current() != Route::MusicPage
        && std::time::Instant::now() < deadline
    {
        desk.app.tick_deck();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(desk.app.deck.shell.nav.current(), Route::MusicPage);
    desk.draw();
}

#[test]
fn spotify_is_not_available_on_wros_yet() {
    if !music_test_home("spotify_is_not_available_on_wros_yet") {
        return;
    }
    let mut desk = Desk::open(book("shell-spotify-wros", true), 100, 30);
    desk.app.wros_music = true;
    let before = desk.app.music.source;
    desk.app.run_action(palette::Action::MusicSource);
    let spotify = music::Source::ALL
        .iter()
        .position(|s| *s == music::Source::Spotify)
        .unwrap();
    desk.app.overlay = Overlay::Sources { sel: spotify };
    desk.draw();
    assert!(
        desk.shows("not available yet"),
        "{}",
        desk.rows().join("\n")
    );
    desk.key(KeyCode::Enter);
    assert_eq!(
        desk.app.overlay,
        Overlay::Sources { sel: spotify },
        "the picker stays open"
    );
    assert_eq!(desk.app.music.source, before, "the source is unchanged");
    assert!(desk.app.msg.contains("isn't available on WrOS yet"));

    // Settings' Source row steps over it too.
    desk.key(KeyCode::Esc);
    music_page(&mut desk);
    for _ in 0..music::Source::ALL.len() {
        desk.choose("Source · ");
        assert_ne!(desk.app.music.source, music::Source::Spotify);
    }
}

#[test]
fn music_settings_show_state_source_and_setup_rows() {
    if !music_test_home("music_settings_show_state_source_and_setup_rows") {
        return;
    }
    let mut desk = Desk::open(book("shell-music-page", true), 100, 30);
    let folder = grimoire_core::paths::home().join("Music/Test Album");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("First.flac"), b"").unwrap();
    music_page(&mut desk);
    assert_eq!(
        crate::app::shell::page_labels(&desk.app, Route::MusicPage),
        [
            "Source · Music files",
            "Plays music in ~/Music and on USB sticks. Found 1 songs in 1 folders.",
            "Open the music player",
        ]
    );
    fs::write(folder.join("Second.flac"), b"").unwrap();
    desk.draw();
    assert!(desk.shows("Found 1 songs in 1 folders."));
    close_settings(&mut desk);
    music_page(&mut desk);
    assert!(desk.shows("Found 2 songs in 1 folders."));
    assert!(!desk.shows("Music · "), "music has no on/off switch");
    desk.choose("Open the music player");
    assert!(matches!(desk.app.overlay, Overlay::Player { .. }));
}

#[test]
fn music_settings_cycle_and_save_every_source() {
    if !music_test_home("music_settings_cycle_and_save_every_source") {
        return;
    }
    let mut desk = Desk::open(book("shell-music-sources", true), 100, 30);
    music_page(&mut desk);
    let sources = music::Source::ALL;
    let start = sources
        .iter()
        .position(|s| *s == desk.app.music.source)
        .unwrap();
    let folder = grimoire_core::paths::home().join("Music");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("New track.flac"), b"").unwrap();
    for offset in 1..=sources.len() {
        desk.choose("Source · ");
        let expected = sources[(start + offset) % sources.len()];
        let cfg = music::Config::load();
        assert_eq!(cfg.source, expected);
        assert_eq!(desk.app.music.source, expected);
        assert!(desk.shows(&format!("Source · {}", expected.label())));
        assert!(
            !desk.app.music.is_awake(),
            "stepping through sources starts none"
        );
        assert_eq!(desk.app.overlay, Overlay::Deck(Page::Settings));
    }
    assert!(desk.shows("Found 1 songs in 1 folders."));
    close_settings(&mut desk);
    desk.app.run_action(palette::Action::MusicSource);
    assert_eq!(desk.app.overlay, Overlay::Sources { sel: start });
    desk.key(KeyCode::Enter);
    assert!(
        desk.app.music.is_awake(),
        "choosing a source is asking for music"
    );
    assert_eq!(desk.app.overlay, Overlay::None);
}

#[test]
fn tab_while_typing_a_search_switches_to_all_of_youtube() {
    if !music_test_home("tab_while_typing_a_search_switches_to_all_of_youtube") {
        return;
    }
    let (mut d, rx) = music_desk("youtube-scope");
    d.app.open_player();
    d.key(KeyCode::Char('/'));
    d.typed("lofi");
    d.draw();
    assert!(d.shows("find on YouTube Music"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Tab);
    d.draw();
    assert!(d.shows("find on all of YouTube"), "{}", d.rows().join("\n"));
    assert!(d.shows("tab: YouTube Music"));
    assert_eq!(
        music::Config::load().youtube_search,
        music::SearchScope::AllOfYoutube,
        "the choice is kept for next time"
    );
    d.key(KeyCode::Enter);
    let sent: Vec<_> = rx.try_iter().collect();
    assert!(
        sent.contains(&music::Cmd::Search {
            query: "lofi".into(),
            scope: music::SearchScope::AllOfYoutube,
        }),
        "{sent:?}"
    );
    assert!(d.shows("searching all of YouTube for “lofi”"));
}

#[test]
fn youtube_plays_as_it_arrives_until_switched_to_after_downloading() {
    if !music_test_home("youtube_plays_as_it_arrives_until_switched_to_after_downloading") {
        return;
    }
    let mut desk = Desk::open(book("youtube-play", true), 100, 30);
    assert_eq!(
        music::Config::load().youtube_play,
        music::YoutubePlay::Stream
    );
    desk.app.toggle_youtube_play();
    assert_eq!(desk.app.msg, "YouTube plays after downloading");
    assert_eq!(
        music::Config::load().youtube_play,
        music::YoutubePlay::Download
    );
    assert!(!desk.app.music.is_awake(), "switching starts no player");
    desk.app.toggle_youtube_play();
    assert_eq!(desk.app.msg, "YouTube plays as it arrives");
    assert_eq!(
        music::Config::load().youtube_play,
        music::YoutubePlay::Stream
    );
}

#[test]
fn jellyfin_setup_masks_password_and_escape_discards_edits() {
    if !music_test_home("jellyfin_setup_masks_password_and_escape_discards_edits") {
        return;
    }
    let mut desk = music_server_desk(
        "shell-jellyfin-cancel",
        music::Config {
            source: music::Source::Jellyfin,
            server: "http://127.0.0.1:8096".into(),
            ..music::Config::default()
        },
    );
    let before = fs::read(music::Config::path()).unwrap();
    assert!(desk.shows("Server · http://127.0.0.1:8096"));
    desk.choose("Set up Jellyfin server…");
    assert!(desk.shows("Server URL · http://127.0.0.1:8096"));
    desk.keys(&[KeyCode::Delete, KeyCode::Tab]);
    desk.typed("writer");
    desk.keys(&[KeyCode::Down, KeyCode::Up, KeyCode::Enter]);
    desk.typed("páss?");
    assert!(desk.shows("Password · •••••"));
    assert!(!desk.shows("páss?"));
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::MusicPage);
    assert_eq!(fs::read(music::Config::path()).unwrap(), before);
    desk.choose("Set up Jellyfin server…");
    assert!(!desk.shows("writer"));
    assert!(!desk.shows("•••••"));
}

#[test]
fn jellyfin_setup_reports_failed_login_without_saving() {
    if !music_test_home("jellyfin_setup_reports_failed_login_without_saving") {
        return;
    }
    let mut desk = music_server_desk(
        "shell-jellyfin-failed",
        music::Config {
            source: music::Source::Jellyfin,
            ..music::Config::default()
        },
    );
    let before = fs::read(music::Config::path()).unwrap();
    assert!(desk.shows("Not set up yet"));
    desk.choose("Set up Jellyfin server…");
    assert!(desk.shows("Server URL · http://localhost:8096"));
    desk.key(KeyCode::Delete);
    desk.typed("http://127.0.0.1:9");
    desk.key(KeyCode::Enter);
    desk.typed("writer");
    desk.key(KeyCode::Enter);
    desk.typed("bad-password");
    desk.keys(&[KeyCode::Enter, KeyCode::Enter]);
    assert!(desk.shows("Signing in to Jellyfin…"));
    wait_music_setup(&mut desk);
    assert!(desk.shows_wrapped("Jellyfin rejected the login"));
    assert!(desk.shows("Not set up yet"));
    assert!(!desk.shows("bad-password"));
    assert_eq!(fs::read(music::Config::path()).unwrap(), before);
}

#[test]
fn plex_setup_saves_server_and_token_before_checking_the_library() {
    if !music_test_home("plex_setup_saves_server_and_token_before_checking_the_library") {
        return;
    }
    let mut desk = music_server_desk(
        "shell-plex-setup",
        music::Config {
            source: music::Source::Plex,
            user_id: "old-jellyfin-user".into(),
            ..music::Config::default()
        },
    );
    assert!(desk.shows("Not set up yet"));
    desk.choose("Set up Plex server…");
    assert!(desk.shows("Server URL · http://localhost:32400"));
    assert!(desk.shows("Get Info → View XML"));
    let server = "http://127.0.0.1:0";
    let token = "fixture-token";
    desk.key(KeyCode::Delete);
    desk.typed(server);
    desk.key(KeyCode::Tab);
    assert!(!dispatch_event(
        &mut desk.app,
        Event::Paste(token.into()),
        &mut desk.armed
    ));
    desk.draw();
    assert!(desk.shows("X-Plex-Token · •••••••••••••"));
    assert!(!desk.shows(token));
    desk.keys(&[KeyCode::Enter, KeyCode::Enter]);
    assert!(desk.shows("Checking the music library…"));
    let cfg = music::Config::load();
    assert_eq!(cfg.source, music::Source::Plex);
    assert!(desk.app.music.is_awake());
    assert_eq!(cfg.server, server);
    assert_eq!(cfg.api_key, token);
    assert!(cfg.user_id.is_empty());
    wait_music_setup(&mut desk);
    assert!(desk.shows_wrapped("asking Plex for its libraries"));
    assert!(desk.shows(&format!("Server · {server}")));
    assert!(!desk.shows(token));
}

#[test]
fn unified_settings_preserve_both_editors_positions_focus_selection_scroll_and_undo() {
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) =
            secondary_book(&format!("shell-retained-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        desk.typed("New original λ words. ");
        desk.app
            .with_editor_view(Pane::Primary, |app| app.editor.select((12, 8), (9, 4)));
        desk.app.editor.select((10, 3), (8, 7));
        desk.app.scroll_editor_view(Pane::Primary, true, 45);
        desk.app.scroll_editor_view(Pane::Secondary, true, 38);
        desk.draw();
        let primary = desk.app.view_position(Pane::Primary).unwrap();
        let secondary = desk.app.view_position(Pane::Secondary).unwrap();
        let source = desk.app.editor.text();
        let workspace = desk.app.deck.state.selected;
        system_panel(&mut desk, 0);
        desk.typed("PASSWORD-LIKE-TEXT-MUST-NOT-ENTER-A-HIDDEN-EDITOR");
        desk.ctrl('x');
        assert_eq!(
            desk.app.editor.text(),
            source,
            "cut is owned by the modal, never the hidden editor"
        );
        assert_eq!(desk.app.view_position(Pane::Secondary).unwrap(), secondary);
        desk.ctrl('z');
        assert_eq!(desk.app.editor.text(), source);
        close_settings(&mut desk);
        assert_eq!(desk.app.view_position(Pane::Primary).unwrap(), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary).unwrap(), secondary);
        assert_eq!(desk.app.deck.state.selected, workspace);
        assert_eq!(desk.app.focus, Focus::Secondary);
        desk.ctrl('z');
        assert_ne!(
            desk.app.editor.text(),
            source,
            "original edit still has its undo history"
        );
    }
}

#[test]
fn unified_settings_reuse_existing_preferences_and_modal_cancel_paths() {
    let mut desk = Desk::open(book("shell-existing-settings", true), 100, 30);
    desk.app.open_settings();
    // Writing › Editor › Line width
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Down);
    let old_width = desk.app.line_width;
    desk.key(KeyCode::Enter);
    assert_ne!(desk.app.line_width, old_width);
    assert_eq!(desk.app.overlay, Overlay::Deck(Page::Settings));
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WritingEditor);
    assert_eq!(desk.app.deck.shell.nav.selected(), 2);
    // Back to Settings, then Look and keyboard › Look › Themes
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Enter);
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Category(Category::Interface)
    );
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    assert!(matches!(desk.app.overlay, Overlay::Themes { .. }));
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.overlay, Overlay::Deck(Page::Settings));
    assert_eq!(desk.app.deck.shell.nav.current(), Route::LookPage);
    assert_eq!(desk.app.deck.shell.nav.selected(), 0);
}

#[test]
fn pomodoro_chime_toggle_round_trips() {
    if !music_test_home("pomodoro_chime_toggle_round_trips") {
        return;
    }
    let mut desk = Desk::open(book("shell-pomodoro-chime", true), 100, 30);
    assert!(desk.app.pomodoro_chime);
    desk.app.open_settings();
    desk.draw();
    desk.choose("Writing");
    desk.choose("Editor");
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WritingEditor);
    desk.choose("Pomodoro chime · on");
    assert!(!desk.app.pomodoro_chime);
    assert!(!Settings::load().pomodoro_chime);
    desk.choose("Pomodoro chime · off");
    assert!(desk.app.pomodoro_chime);
    assert!(Settings::load().pomodoro_chime);
}

#[test]
fn the_manuscript_page_turns_catalogue_search_off() {
    if !music_test_home("the_manuscript_page_turns_catalogue_search_off") {
        return;
    }
    let mut desk = Desk::open(book("shell-catalogue-search", true), 100, 30);
    assert!(desk.app.catalogue_on);
    assert_eq!(
        desk.app.new_catalogue_search().status(),
        &crate::catalogue::SearchStatus::Idle
    );
    desk.app.open_settings();
    desk.draw();
    desk.choose("Writing");
    desk.choose("Manuscript");
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WritingManuscript);
    assert!(
        desk.rows()
            .iter()
            .any(|r| r.contains("Search catalogues online from @ and Add a source · on"))
    );
    desk.choose("Search catalogues online from @ and Add a source");
    assert!(!desk.app.catalogue_on);
    desk.draw();
    assert!(
        desk.rows()
            .iter()
            .any(|r| r.contains("Search catalogues online from @ and Add a source · off")),
        "the row says the setting is off now"
    );
    assert!(!Settings::load().catalogue_search);
    assert_eq!(
        desk.app.new_catalogue_search().status(),
        &crate::catalogue::SearchStatus::Off
    );

    close_settings(&mut desk);
    let other = tempfile::tempdir().unwrap();
    project::scaffold(other.path()).unwrap();
    assert!(desk.app.open_book(other.path()), "{}", desk.app.msg);
    assert!(!desk.app.catalogue_on);
}

#[test]
fn unified_settings_preserve_future_and_externally_changed_preferences() {
    let root = book("shell-future", true);
    let path = root.join(".grimoire/writingdeck/shell.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let future = "{\"version\":99,\"selections\":[],\"future\":\"kept\"}\n";
    fs::write(&path, future).unwrap();
    let mut desk = Desk::open(root, 80, 24);
    desk.app.open_settings();
    desk.key(KeyCode::Esc);
    assert_eq!(fs::read_to_string(&path).unwrap(), future);
    let root = book("shell-external", true);
    let path = root.join(".grimoire/writingdeck/shell.json");
    let mut desk = Desk::open(root, 80, 24);
    desk.app.open_settings();
    desk.key(KeyCode::Esc);
    let external = "{\"version\":1,\"selections\":[]}\n";
    fs::write(&path, external).unwrap();
    desk.app.open_settings();
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Esc);
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
}

#[test]
fn unified_settings_backend_failure_is_native_and_writing_remains_available() {
    struct Failed;
    impl wros_sys::Backend for Failed {
        fn request(&mut self, _: wros_sys::Request) -> anyhow::Result<wros_sys::Reply> {
            anyhow::bail!("fixture service disconnected")
        }
    }
    let mut desk = Desk::open(book("shell-failed-service", true), 80, 24);
    desk.app.focus = Focus::Editor;
    desk.app.deck.use_test_backend(Box::new(Failed));
    system_panel(&mut desk, 0);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.busy && std::time::Instant::now() < deadline {
        desk.app.tick_deck();
        std::thread::yield_now();
    }
    desk.draw();
    assert!(desk.shows("fixture service disconnected"));
    assert!(desk.app.deck.snapshot.is_none());
    close_settings(&mut desk);
    desk.typed("Writing remains available offline. ");
    assert!(
        desk.app
            .editor
            .text()
            .contains("Writing remains available offline.")
    );
}

#[test]
fn unified_settings_power_confirmation_and_display_unavailability_are_honest() {
    let mut desk = Desk::open(book("shell-power-display", true), 80, 24);
    system_panel(&mut desk, 2);
    for _ in 0..4 {
        desk.key(KeyCode::Down);
    }
    desk.key(KeyCode::Enter);
    assert!(matches!(
        desk.app.overlay,
        Overlay::Deck(Page::Power { yes: false, .. })
    ));
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.overlay, Overlay::Deck(Page::Settings));
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Up);
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::End);
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Warm screen"));
    assert!(!desk.app.deck.busy, "no fabricated warmth request was sent");
}

fn wait_system(desk: &mut Desk) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.busy && std::time::Instant::now() < end {
        desk.app.tick_deck();
        std::thread::yield_now();
    }
    assert!(!desk.app.deck.busy);
    desk.draw();
}

fn record_widget_requests(
    desk: &mut Desk,
) -> std::sync::Arc<std::sync::Mutex<Vec<wros_sys::Request>>> {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, Reply, Request, Simulated};

    struct Recorder {
        calls: Arc<Mutex<Vec<Request>>>,
        simulator: Simulated,
    }
    impl Backend for Recorder {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.calls.lock().unwrap().push(request.clone());
            match request {
                Request::Wifi(_) | Request::Brightness(_) => {
                    Ok(Reply::Message("request completed".into()))
                }
                other => self.simulator.request(other),
            }
        }
    }

    let calls = Arc::new(Mutex::new(Vec::new()));
    desk.app.deck.use_test_backend(Box::new(Recorder {
        calls: calls.clone(),
        simulator: Simulated::laptop(),
    }));
    calls
}

#[test]
fn brightness_popup_sends_request_and_floors_at_5() {
    use crate::app::shell::Panel;
    use crate::gauges::Widget;
    use wros_sys::Request;

    let mut desk = widget_desk("widget-brightness");
    let calls = record_widget_requests(&mut desk);
    desk.app.deck.gauges.light = Some(10);
    desk.app.deck.snapshot = Some(wros_sys::Snapshot {
        brightness_percent: Some(10),
        ..Default::default()
    });
    let anchor = click_widget(&mut desk, Widget::Battery);
    assert!(desk.shows("Battery 76%  /  2h 15m left"));
    for (key, percent) in [
        (KeyCode::Right, 15),
        (KeyCode::Left, 10),
        (KeyCode::Left, 5),
        (KeyCode::Left, 5),
    ] {
        desk.key(key);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.gauges.light, Some(percent));
        assert_eq!(
            desk.app.deck.snapshot.as_ref().unwrap().brightness_percent,
            Some(percent)
        );
    }
    assert_eq!(
        *calls.lock().unwrap(),
        [
            Request::Brightness(15),
            Request::Brightness(10),
            Request::Brightness(5),
            Request::Brightness(5),
        ]
    );
    desk.app.on_click(anchor.right() - 1, anchor.y - 1);
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Panel(Panel::Power)
    );

    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);
    click_widget(&mut desk, Widget::Battery);
    desk.keys(&[KeyCode::Down, KeyCode::Enter]);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WarmScreen);
    wait_system(&mut desk);
    assert_eq!(calls.lock().unwrap().last(), Some(&Request::DisplayStatus));
}

#[test]
fn volume_popup_steps_by_5() {
    use crate::gauges::Widget;
    use wros_sys::Request;

    let mut desk = widget_desk("widget-volume");
    let calls = record_widget_requests(&mut desk);
    desk.app.music.state = music::State::Playing(music::Track {
        title: "A quiet track".into(),
        artist: "Local artist".into(),
        progress: 0.0,
        duration: 60.0,
        playing: true,
    });
    click_widget(&mut desk, Widget::Sound);
    assert!(desk.shows("Volume  70%"));
    assert!(desk.shows("Output: Default sound card"));
    assert!(desk.shows("A quiet track / Local artist"));
    assert!(desk.shows("Pause"));
    assert!(desk.shows("Next track"));
    for (key, current, next) in [
        (KeyCode::Right, 70, 75),
        (KeyCode::Left, 75, 70),
        (KeyCode::Right, 98, 100),
        (KeyCode::Left, 2, 0),
    ] {
        assert_eq!(
            desk.app.overlay,
            Overlay::Widget {
                kind: Widget::Sound,
                sel: 0,
            }
        );
        desk.app.deck.gauges.volume = Some(current);
        desk.key(key);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.gauges.volume, Some(next));
    }
    desk.keys(&[KeyCode::Down, KeyCode::Enter]);
    wait_system(&mut desk);
    assert!(desk.shows("Unmute"));
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    desk.keys(&[KeyCode::End, KeyCode::Enter]);
    wait_system(&mut desk);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::SoundView);
    assert_eq!(
        *calls.lock().unwrap(),
        [
            Request::SetVolume(75),
            Request::SetVolume(70),
            Request::SetVolume(100),
            Request::SetVolume(0),
            Request::SetMute(true),
            Request::SetMute(false),
            Request::AudioStatus,
        ]
    );
}

#[test]
fn wifi_popup_lists_networks_and_toggles() {
    use crate::app::shell::Panel;
    use crate::gauges::Widget;
    use wros_sys::Request;

    let mut desk = widget_desk("widget-wifi");
    let calls = record_widget_requests(&mut desk);
    click_widget(&mut desk, Widget::Wifi);
    assert!(desk.shows("Looking for networks…"));
    wait_system(&mut desk);
    assert!(desk.shows("✓ WrOS-Studio  95%"));
    assert!(desk.shows("WriterDeck-Cafe  78%"));
    assert!(desk.shows("PublicLibrary  52%"));

    desk.keys(&[KeyCode::Down, KeyCode::Enter]);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiConnect);
    let form = desk.app.deck.shell.wifi_form.as_ref().unwrap();
    assert_eq!(form.network.ssid, "WriterDeck-Cafe");
    assert!(form.password.is_empty());
    assert_eq!(*calls.lock().unwrap(), [Request::ScanWifi]);
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiNetworks);
    for _ in 0..4 {
        desk.key(KeyCode::Esc);
    }
    assert_eq!(desk.app.overlay, Overlay::None);

    click_widget(&mut desk, Widget::Wifi);
    assert!(desk.shows("Turn Wi-Fi off"));
    desk.keys(&[KeyCode::End, KeyCode::Up, KeyCode::Enter]);
    wait_system(&mut desk);
    assert!(desk.shows("Turn Wi-Fi on"));
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    assert!(desk.shows("Turn Wi-Fi off"));
    assert!(desk.shows("✓ WrOS-Studio  95%"));
    assert_eq!(
        *calls.lock().unwrap(),
        [
            Request::ScanWifi,
            Request::Wifi(false),
            Request::Wifi(true),
            Request::ScanWifi,
        ]
    );
    desk.keys(&[KeyCode::End, KeyCode::Enter]);
    wait_system(&mut desk);
    assert_eq!(
        desk.app.deck.shell.nav.current(),
        Route::Panel(Panel::Network)
    );
}

#[test]
fn native_read_only_system_views_keep_editor_state_and_failed_refresh_drops_stale_results() {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use wros_sys::{Backend, Reply, Request, Simulated};
    struct Services {
        calls: Arc<Mutex<Vec<Request>>>,
        fail: Arc<AtomicBool>,
        simulator: Simulated,
    }
    impl Backend for Services {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.calls.lock().unwrap().push(request.clone());
            if request == Request::ScanWifi && self.fail.load(Ordering::Relaxed) {
                anyhow::bail!("scan service stopped");
            }
            self.simulator.request(request)
        }
    }
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let mut desk = Desk::open(
            book(&format!("native-service-views-{width}"), true),
            width,
            height,
        );
        let calls = Arc::new(Mutex::new(Vec::new()));
        let fail = Arc::new(AtomicBool::new(false));
        desk.app.deck.use_test_backend(Box::new(Services {
            calls: calls.clone(),
            fail: fail.clone(),
            simulator: Simulated::laptop(),
        }));
        desk.app.focus = Focus::Editor;
        desk.typed("Original λ draft. ");
        let original = desk.app.editor.text();
        let position = desk.app.view_position(Pane::Primary);
        system_panel(&mut desk, 0);
        wait_system(&mut desk);
        desk.key(KeyCode::Home);
        desk.choose("Scan Wi-Fi networks");
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiNetworks);
        assert!(desk.shows("WrOS-Studio"));
        assert!(desk.shows("SIMULATED"));
        desk.typed("DO-NOT-ENTER-THE-EDITOR");
        desk.ctrl('z');
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary), position);
        // Selecting a scanned network opens the protected enrollment screen
        // without transmitting credentials or connecting until confirmed.
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiConnect);
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::ConnectWifi { .. }))
        );
        desk.key(KeyCode::Esc);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiNetworks);
        fail.store(true, Ordering::Relaxed);
        desk.key(KeyCode::Home);
        desk.key(KeyCode::Enter);
        assert!(desk.app.deck.shell.wifi_networks.is_none());
        wait_system(&mut desk);
        assert!(desk.shows("Couldn't scan for Wi-Fi"));
        assert!(desk.shows("Make sure Wi-Fi is on"));
        assert!(!desk.shows("scan service stopped"));
        assert!(!desk.shows("WrOS-Studio"));
        desk.key(KeyCode::Esc);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::SavedWifi);
        assert!(desk.shows("HomeOffice"));
        for _ in 0..4 {
            desk.key(KeyCode::Esc);
        }
        assert_eq!(desk.app.overlay, Overlay::None);
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary), position);
        desk.ctrl('z');
        assert_ne!(desk.app.editor.text(), original);
    }
}

#[test]
fn accounts_storage_and_package_views_are_read_only_and_do_not_offer_fake_cloud_or_recovery() {
    use wros_sys::Simulated;
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let mut desk = Desk::open(
            book(&format!("native-service-availability-{width}"), true),
            width,
            height,
        );
        desk.app
            .deck
            .use_test_backend(Box::new(Simulated::laptop()));
        desk.app.open_settings();
        for _ in 0..3 {
            desk.key(KeyCode::Down);
        }
        desk.key(KeyCode::Enter);
        // Backups and accounts: Backups, Google Drive, Local accounts.
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::LocalAccounts);
        assert!(desk.shows("UID 1000"));
        desk.key(KeyCode::Esc);
        desk.key(KeyCode::Up);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::GoogleAccount);
        assert!(desk.shows("Google Drive is not connected"));
        desk.key(KeyCode::Enter);
        assert!(!desk.app.deck.busy);
        for route in [Route::GoogleDrive, Route::SyncPanel, Route::RecoveryView] {
            desk.app.deck.shell.nav.reset(route);
            desk.draw();
            assert!(!desk.app.deck.busy);
            assert!(!desk.shows("Connected via OAuth"));
            assert!(!desk.shows("Healthy"));
            // Opening the view alone must not enroll or transmit anything.
            assert!(!desk.app.deck.busy);
        }
        system_panel(&mut desk, 3);
        wait_system(&mut desk);
        desk.choose("Mounted filesystems");
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::StorageDevicesView);
        assert!(desk.shows("MiB free"));
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        desk.key(KeyCode::Home);
        desk.choose("Preview cached package plan");
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::UpdatesView);
        assert!(desk.shows("No package download"));
        assert!(
            desk.app
                .deck
                .shell
                .updates
                .as_ref()
                .unwrap()
                .status
                .contains("SIMULATED")
        );
    }
}

#[test]
fn native_timezone_filter_cancel_confirmation_and_failure_keep_the_original_editor() {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use wros_sys::{Backend, Reply, Request, Simulated};
    struct TimeBackend {
        calls: Arc<Mutex<Vec<Request>>>,
        fail: Arc<AtomicBool>,
        simulator: Simulated,
    }
    impl Backend for TimeBackend {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.calls.lock().unwrap().push(request.clone());
            if matches!(request, Request::SetTimezone(_)) && self.fail.load(Ordering::Relaxed) {
                anyhow::bail!("timezone authorization unavailable");
            }
            self.simulator.request(request)
        }
    }
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let mut desk = Desk::open(book(&format!("timezone-{width}"), true), width, height);
        let calls = Arc::new(Mutex::new(vec![]));
        let fail = Arc::new(AtomicBool::new(false));
        desk.app.deck.use_test_backend(Box::new(TimeBackend {
            calls: calls.clone(),
            fail: fail.clone(),
            simulator: Simulated::laptop(),
        }));
        desk.app.focus = Focus::Editor;
        desk.typed("Original timezone context. ");
        let original = desk.app.editor.text();
        let position = desk.app.view_position(Pane::Primary);
        system_panel(&mut desk, 4);
        wait_system(&mut desk);
        desk.choose("Choose timezone");
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::Timezones);
        desk.typed("tokyo");
        assert!(desk.shows("Asia/Tokyo"));
        desk.key(KeyCode::Enter);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::TimezoneConfirm);
        assert!(desk.shows("Cancel timezone change"));
        desk.key(KeyCode::Enter); // Cancel is the default.
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::SetTimezone(_)))
        );
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Down);
        fail.store(true, Ordering::Relaxed);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert!(desk.shows("timezone authorization unavailable"));
        assert_eq!(desk.app.deck.shell.nav.current(), Route::TimezoneConfirm);
        assert_eq!(
            desk.app.deck.snapshot.as_ref().unwrap().timezone.as_deref(),
            Some("America/Los_Angeles")
        );
        fail.store(false, Ordering::Relaxed);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(
            desk.app.deck.shell.nav.current(),
            Route::Panel(crate::app::shell::Panel::DateTime)
        );
        assert_eq!(
            desk.app.deck.snapshot.as_ref().unwrap().timezone.as_deref(),
            Some("Asia/Tokyo")
        );
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary), position);
        close_settings(&mut desk);
        desk.ctrl('z');
        assert_ne!(desk.app.editor.text(), original);
    }
}
fn open_warm(desk: &mut Desk) {
    system_panel(desk, 1);
    wait_system(desk);
    desk.key(KeyCode::End);
    desk.key(KeyCode::Enter);
    wait_system(desk);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WarmScreen);
}
/// Choose the option at `row` of the screen's rows (descriptions included).
fn choose_warm_row(desk: &mut Desk, row: usize) {
    desk.app.deck.shell.nav.select(row, 64);
    desk.key(KeyCode::Enter);
}

#[test]
fn night_light_settings_offer_both_temperatures_and_separate_webcam_consent() {
    let mut desk = Desk::open(book("night-light-settings", true), 100, 40);
    desk.app.deck.simulate();
    desk.app.deck.shell.wayland_display = true;
    open_warm(&mut desk);
    let screen = desk.rows().join("\n");
    assert!(screen.contains("Day temperature: 6500 K"), "{screen}");
    assert!(screen.contains("Night temperature"), "{screen}");
    assert!(screen.contains("Automatic brightness: off"), "{screen}");
    assert!(screen.contains("Webcam for room light: off"), "{screen}");

    desk.choose("Day temperature: 6500 K");
    desk.choose("Preview choice");
    wait_system(&mut desk);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::WarmPreview);
    desk.choose("Keep these display settings");
    wait_system(&mut desk);
    assert_eq!(desk.app.deck.shell.night.day_kelvin, 6400);
    assert_eq!(desk.app.deck.shell.night.night_kelvin, 3300);

    desk.choose("Automatic brightness: off");
    wait_system(&mut desk);
    assert!(desk.shows("Webcam for room light: off"));
    desk.choose("Webcam for room light: off");
    wait_system(&mut desk);
    assert!(desk.shows("Webcam for room light: on"));
    desk.choose("Webcam for room light: on");
    wait_system(&mut desk);
    assert!(desk.shows("Webcam for room light: off"));
}

#[test]
fn warm_screen_preview_confirm_cancel_and_timeout_retain_both_editors() {
    use std::time::{Duration, Instant};
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) = secondary_book(&format!("warm-retain-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        desk.typed("Warm light; original words. ");
        desk.app.editor.select((10, 3), (8, 7));
        desk.draw();
        let before = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary).unwrap();
        let secondary = desk.app.view_position(Pane::Secondary).unwrap();
        desk.app.deck.simulate();
        open_warm(&mut desk);
        assert_eq!(desk.app.deck.shell.warmth.kelvin, 2200);
        choose_warm_row(&mut desk, 4);
        assert_eq!(desk.app.deck.shell.warmth.kelvin, 2100);
        choose_warm_row(&mut desk, 8);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WarmPreview);
        desk.ctrl('x');
        assert_eq!(desk.app.editor.text(), before);
        desk.typed("should not enter manuscript");
        assert_eq!(desk.app.editor.text(), before);
        desk.key(KeyCode::Esc);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.warmth.kelvin, 2200);
        choose_warm_row(&mut desk, 4);
        choose_warm_row(&mut desk, 8);
        wait_system(&mut desk);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.warmth.kelvin, 2100);
        choose_warm_row(&mut desk, 8);
        wait_system(&mut desk);
        desk.app.deck.shell.warm_preview.as_mut().unwrap().1 =
            Instant::now() - Duration::from_secs(1);
        desk.app.tick_deck();
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WarmScreen);
        for _ in 0..4 {
            desk.key(KeyCode::Esc);
        }
        assert_eq!(desk.app.overlay, Overlay::None);
        assert_eq!(desk.app.editor.text(), before);
        assert_eq!(desk.app.view_position(Pane::Primary).unwrap(), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary).unwrap(), secondary);
        assert_eq!(desk.app.focus, Focus::Secondary);
        desk.ctrl('z');
        assert_ne!(desk.app.editor.text(), before);
    }
}

#[test]
fn warm_screen_missing_service_has_no_preview_and_leaves_writing_available() {
    let mut desk = Desk::open(book("warm-unavailable", true), 80, 24);
    open_warm(&mut desk);
    choose_warm_row(&mut desk, 8);
    assert!(!desk.app.deck.busy);
    assert!(desk.app.deck.shell.warm_preview.is_none());
    assert!(desk.shows("unavailable or unchecked"));
}

#[test]
fn late_warm_preview_is_cancelled_without_reopening_settings() {
    use std::sync::{Arc, Mutex, mpsc};
    use wros_sys::{Backend, Reply, Request, Simulated};
    struct Delayed {
        backend: Simulated,
        entered: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
        calls: Arc<Mutex<Vec<Request>>>,
    }
    impl Backend for Delayed {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.calls.lock().unwrap().push(request.clone());
            if matches!(request, Request::DisplayPreview(_)) {
                self.entered.send(()).unwrap();
                self.release
                    .recv_timeout(std::time::Duration::from_secs(60))
                    .unwrap();
            }
            self.backend.request(request)
        }
    }
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut desk = Desk::open(book("warm-late", true), 80, 24);
    desk.app.deck.use_test_backend(Box::new(Delayed {
        backend: Simulated::laptop(),
        entered: entered_tx,
        release: release_rx,
        calls: calls.clone(),
    }));
    open_warm(&mut desk);
    choose_warm_row(&mut desk, 8);
    entered_rx
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap();
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);
    assert_eq!(desk.app.overlay, Overlay::None);
    release_tx.send(()).unwrap();
    wait_system(&mut desk);
    assert_eq!(desk.app.overlay, Overlay::None);
    assert!(desk.app.deck.shell.warm_preview.is_none());
    assert!(
        calls
            .lock()
            .unwrap()
            .iter()
            .any(|r| matches!(r, Request::DisplayCancel(_)))
    );
}

#[test]
fn unavailable_suspend_never_reaches_the_worker_and_retains_editors_at_four_sizes() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, PowerAction, Reply, Request, Simulated};
    struct Recorded(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Recorded {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) =
            secondary_book(&format!("suspend-guard-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        desk.typed("Keep both original editors. ");
        desk.app.editor.select((10, 3), (8, 7));
        desk.draw();
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary).unwrap();
        let secondary = desk.app.view_position(Pane::Secondary).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        desk.app
            .deck
            .use_test_backend(Box::new(Recorded(calls.clone(), Simulated::laptop())));
        system_panel(&mut desk, 2);
        wait_system(&mut desk);
        // Native Power: unavailable Suspend is a description the cursor never reaches.
        desk.key(KeyCode::Home);
        for _ in 0..12 {
            assert!(!desk.shows("▸ Suspend unavailable"));
            desk.key(KeyCode::Down);
        }
        assert_eq!(desk.app.overlay, Overlay::Deck(Page::Settings));
        assert!(desk.shows("  Suspend unavailable: secure screen locking"));
        close_settings(&mut desk);
        desk.app.overlay = Overlay::Deck(Page::System { sel: 8 });
        desk.key(KeyCode::Enter);
        assert!(matches!(
            desk.app.overlay,
            Overlay::Deck(Page::System { .. })
        ));
        assert!(desk.shows("secure screen locking"));
        // A future caller cannot bypass the menu by creating an old confirmed
        // modal. The Linux adapter separately refuses direct typed requests.
        desk.app.overlay = Overlay::Deck(Page::Power {
            action: PowerAction::Suspend,
            yes: true,
        });
        desk.draw();
        assert!(desk.shows("Suspend unavailable"));
        assert!(!desk.shows("YES, proceed"));
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::Power(_)))
        );
        desk.key(KeyCode::Esc);
        assert_eq!(desk.app.overlay, Overlay::None);
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary).unwrap(), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary).unwrap(), secondary);
        assert_eq!(desk.app.focus, Focus::Secondary);
        desk.ctrl('z');
        assert_ne!(desk.app.editor.text(), original);
    }
}

#[test]
fn supported_power_actions_still_require_confirmation_and_successful_saves() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, PowerAction, Reply, Request, Simulated};
    struct Recorded(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Recorded {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    for (selection, expected) in [(9, PowerAction::Shutdown), (10, PowerAction::Restart)] {
        let mut desk = Desk::open(book(&format!("power-guard-{selection}"), true), 100, 30);
        let calls = Arc::new(Mutex::new(Vec::new()));
        desk.app
            .deck
            .use_test_backend(Box::new(Recorded(calls.clone(), Simulated::laptop())));
        desk.app.open_system_settings();
        wait_system(&mut desk);
        desk.app.overlay = Overlay::Deck(Page::System { sel: selection });
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Enter); // Default is Cancel.
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::Power(_)))
        );
        desk.app.overlay = Overlay::None;
        desk.app.focus = Focus::Editor;
        desk.typed("New original before power confirmation. ");
        desk.app.overlay = Overlay::Deck(Page::System { sel: selection });
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Right);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert!(calls.lock().unwrap().contains(&Request::Power(expected)));
        assert!(
            fs::read_to_string(first_scene(&desk.root))
                .unwrap()
                .contains("New original before power confirmation.")
        );
        calls.lock().unwrap().clear();
        // External source replacement triggers the existing save conflict gate.
        desk.app.overlay = Overlay::None;
        desk.app.focus = Focus::Editor;
        desk.typed("Unsaved source with an external conflict. ");
        fs::write(
            first_scene(&desk.root),
            "External source must be preserved.\n",
        )
        .unwrap();
        desk.app.overlay = Overlay::Deck(Page::Power {
            action: PowerAction::Restart,
            yes: true,
        });
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::Power(_)))
        );
        assert_eq!(
            fs::read_to_string(first_scene(&desk.root)).unwrap(),
            "External source must be preserved.\n"
        );
        assert!(desk.shows("Power unchanged"));
        assert!(
            fs::read_dir(first_scene(&desk.root).parent().unwrap())
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| fs::read_to_string(entry.path())
                    .is_ok_and(|text| text.contains("Unsaved source with an external conflict.")))
        );
    }
}

#[test]
fn suspend_from_power_uses_the_console_handoff_after_saving() {
    use wros_sys::PowerAction;
    let mut desk = Desk::open(book("suspend-save", true), 100, 30);
    desk.app.deck.lock_available = true;
    desk.app.deck.suspend_available = true;
    desk.app.overlay = Overlay::None;
    desk.app.focus = Focus::Editor;
    desk.typed("Save this before suspend. ");
    desk.app.overlay = Overlay::Deck(Page::Power {
        action: PowerAction::Suspend,
        yes: true,
    });
    desk.key(KeyCode::Enter);
    assert!(desk.app.deck.suspend_requested);
    assert!(
        fs::read_to_string(first_scene(&desk.root))
            .unwrap()
            .contains("Save this before suspend.")
    );
    assert!(
        !desk.app.deck.busy,
        "no raw system power request may be sent"
    );
}

#[test]
fn confirmed_power_waits_for_backup_and_sync_then_goes_ahead() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, PowerAction, Reply, Request, Simulated};
    struct Recorded(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Recorded {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    let mut desk = Desk::open(book("power-with-book-jobs", true), 100, 30);
    let calls = Arc::new(Mutex::new(Vec::new()));
    desk.app
        .deck
        .use_test_backend(Box::new(Recorded(calls.clone(), Simulated::laptop())));
    for (action, backup, said) in [
        (
            PowerAction::Shutdown,
            true,
            "Shutting down when the backup finishes",
        ),
        (
            PowerAction::Restart,
            false,
            "Restarting when the sync finishes",
        ),
    ] {
        if backup {
            desk.app.deck.shell.backup.job =
                Some(crate::backup_service::Job::running_for_test(None));
        } else {
            desk.app.deck.shell.backup.sync.job =
                Some(crate::backup_service::Job::running_for_test(None));
        }
        desk.app.overlay = Overlay::Deck(Page::Power {
            action: action.clone(),
            yes: true,
        });
        desk.key(KeyCode::Enter);
        wait_system(&mut desk); // The System page reads the status when it opens.
        assert!(
            desk.app.deck.power_wait.is_some(),
            "no power request while it runs"
        );
        desk.draw();
        assert!(
            desk.shows_wrapped(said) && desk.shows_wrapped("Esc cancels"),
            "the wait is said on screen (#168): {:#?}",
            desk.rows()
        );
        desk.app.tick_deck();
        assert!(desk.app.deck.power_wait.is_some(), "still waiting");
        desk.app.deck.shell.backup.job = None;
        desk.app.deck.shell.backup.sync.job = None;
        assert!(
            !calls
                .lock()
                .unwrap()
                .contains(&Request::Power(action.clone()))
        );
        desk.app.tick_deck();
        wait_system(&mut desk);
        assert!(
            calls
                .lock()
                .unwrap()
                .contains(&Request::Power(action.clone())),
            "goes ahead by itself once it finished"
        );
        assert!(desk.app.deck.power_wait.is_none());
        calls.lock().unwrap().clear();
    }
}

#[test]
fn a_waiting_restart_is_cancelled_with_esc() {
    use wros_sys::PowerAction;

    let mut desk = Desk::open(book("power-wait-cancel", true), 100, 30);
    desk.app.deck.simulate();
    desk.app.deck.shell.backup.sync.job = Some(crate::backup_service::Job::running_for_test(None));
    desk.app.overlay = Overlay::Deck(Page::Power {
        action: PowerAction::Restart,
        yes: true,
    });
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    assert!(desk.app.deck.power_wait.is_some());
    desk.key(KeyCode::Esc);
    assert!(desk.app.deck.power_wait.is_none());
    desk.draw();
    assert!(
        desk.shows_wrapped("Restarting cancelled. The sync carries on."),
        "{:#?}",
        desk.rows()
    );
    desk.app.deck.shell.backup.sync.job = None;
    desk.app.tick_deck();
    assert!(!desk.app.deck.busy, "nothing restarts after a cancel");
}

#[test]
fn settings_says_what_a_running_system_request_does() {
    let mut desk = Desk::open(book("busy-line", true), 100, 30);
    desk.app.open_system_settings();
    desk.app.deck.busy = true;
    desk.app.deck.running = Some((
        (&wros_sys::Request::FetchOnlineUpdate).into(),
        std::time::Instant::now() - std::time::Duration::from_secs(42),
    ));
    desk.draw();
    assert!(
        desk.shows_wrapped("Downloading the WrOS update… · 0:42"),
        "not a generic 'request pending' (#167): {:#?}",
        desk.rows()
    );
    desk.app.deck.fetch_progress = wros_sys::FetchProgress::parse(
        r#"{"step":"download","version":"0.1.0~rc20","done":34500000,"total":72000000}"#,
    );
    desk.draw();
    assert!(
        desk.shows_wrapped("Downloading WrOS 0.1.0~rc20: 34 of 72 MB (47%) · 0:42"),
        "{:#?}",
        desk.rows()
    );
}

#[test]
fn console_lock_keeps_the_original_context_and_refuses_unsaved_conflicts() {
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) =
            secondary_book(&format!("console-lock-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        desk.typed("Retain both editors through independent locking. ");
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary);
        let secondary = desk.app.view_position(Pane::Secondary);
        desk.app.deck.lock_available = true; // Only the request flag; no helper is run in a UI test.
        desk.app.request_console_lock();
        assert!(desk.app.deck.lock_requested);
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary), secondary);
        desk.app.deck.lock_requested = false;
        desk.typed("New edits with a conflicted original. ");
        fs::write(&note, "External original remains authoritative.\n").unwrap();
        desk.app.request_console_lock();
        assert!(!desk.app.deck.lock_requested);
        assert_eq!(
            fs::read_to_string(&note).unwrap(),
            "External original remains authoritative.\n"
        );
        assert!(
            desk.app
                .deck
                .shell
                .notices
                .latest()
                .unwrap()
                .contains("unsaved buffers or source conflicts")
        );
        assert!(
            fs::read_dir(note.parent().unwrap())
                .unwrap()
                .filter_map(Result::ok)
                .any(|entry| fs::read_to_string(entry.path())
                    .is_ok_and(|text| text.contains("New edits with a conflicted original.")))
        );
    }
}

#[test]
fn live_session_uses_shared_surfaces_and_never_requests_personal_lock() {
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) =
            secondary_book(&format!("live-session-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        let original = desk.app.editor.text();
        let position = desk.app.view_position(Pane::Secondary);
        desk.app.deck.live_session = true;
        desk.app.deck.lock_available = true; // A stale capability must not enable a personal lock.
        system_panel(&mut desk, 2);
        desk.draw();
        assert!(desk.shows("Live session"));
        assert!(desk.shows("personal lock unavailable"));
        desk.app.request_console_lock();
        assert!(!desk.app.deck.lock_requested);
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Secondary), position);
    }
}

#[test]
fn live_media_asks_once_install_or_try() {
    for (width, height) in [(80, 24), (160, 50)] {
        let mut desk = Desk::open(
            book(&format!("live-install-try-{width}"), true),
            width,
            height,
        );
        desk.app.init_wros(true);
        assert_eq!(desk.app.overlay, Overlay::None);

        desk.app.deck.live_session = true;
        desk.app.deck.installer_available = true;
        desk.app.init_wros(true);
        desk.draw();
        assert!(desk.shows("Install WrOS to disk"));
        assert!(desk.shows("▸ Try it first"));
        desk.key(KeyCode::Enter);
        assert!(!desk.app.deck.installer_requested);
        assert_eq!(desk.app.overlay, Overlay::None);
        desk.app.init_wros(true);
        assert_eq!(desk.app.overlay, Overlay::None);

        let mut desk = Desk::open(
            book(&format!("live-install-start-{width}"), true),
            width,
            height,
        );
        desk.app.deck.live_session = true;
        desk.app.deck.installer_available = true;
        desk.app.init_wros(true);
        desk.key(KeyCode::Up);
        assert!(desk.shows("▸ Install WrOS to disk"));
        desk.key(KeyCode::Enter);
        assert!(desk.app.deck.installer_requested);
        assert_eq!(desk.app.overlay, Overlay::None);
        desk.app.init_wros(true);
        assert_eq!(desk.app.overlay, Overlay::None);
    }
}

/// A live stick's first start has two things to show: whether to install is
/// asked first, and the welcome page comes after it.
#[test]
fn the_welcome_page_waits_for_the_live_install_question() {
    let live = |tag: &str| {
        let mut desk = Desk::open(book(tag, true), 120, 35);
        desk.app.deck.live_session = true;
        desk.app.deck.installer_available = true;
        desk.app.init_wros(true);
        desk.app.greet();
        desk.draw();
        assert!(desk.shows("▸ Try it first"), "{}", desk.screen());
        desk
    };
    for answer in [KeyCode::Enter, KeyCode::Esc] {
        let mut desk = live(&format!("live-greet-{answer:?}"));
        desk.key(answer);
        assert!(!desk.app.deck.installer_requested);
        assert_eq!(desk.app.overlay, Overlay::Welcome { sel: 0 }, "{answer:?}");
        desk.key(KeyCode::Enter);
        assert_eq!(desk.app.overlay, Overlay::None, "it comes once");
    }
    let mut desk = live("live-greet-install");
    desk.key(KeyCode::Up);
    desk.key(KeyCode::Enter);
    assert!(desk.app.deck.installer_requested);
    assert_eq!(desk.app.overlay, Overlay::None);

    // With nothing to ask, the page is there at once.
    let mut desk = Desk::open(book("greet-plain", true), 120, 35);
    desk.app.init_wros(true);
    desk.app.greet();
    assert_eq!(desk.app.overlay, Overlay::Welcome { sel: 0 });
}

#[test]
fn live_media_keeps_the_installer_in_the_power_menu_with_confirmation() {
    for (width, height) in [(80, 24), (160, 50)] {
        let mut desk = Desk::open(
            book(&format!("live-install-row-{width}"), true),
            width,
            height,
        );
        desk.menu(&["Power"]);
        assert!(!desk.shows("Install WrOS to disk"));
        desk.key(KeyCode::Esc);

        desk.app.deck.live_session = true;
        desk.app.deck.installer_available = true;
        desk.app.overlay = Overlay::None;

        desk.menu(&["Power"]);
        assert!(desk.shows("▸ Install WrOS to disk"));
        let rows = desk.app.bar_rows(crate::palette::Title::Power);
        assert_eq!(rows[1].label, "Lock");
        assert_eq!(rows[1].dim, Some("A live session has no personal lock."));
        desk.choose("Install WrOS to disk");
        assert_eq!(desk.app.deck.shell.nav.current(), Route::InstallerConfirm);
        desk.key(KeyCode::Enter);
        assert!(!desk.app.deck.installer_requested);

        desk.app.deck.installer_available = false;
        desk.app.overlay = Overlay::None;
        desk.menu(&["Power", "Install WrOS to disk"]);
        assert!(
            desk.menu_open(),
            "the dimmed installer row stays in the menu"
        );
    }
}

#[test]
fn the_power_menus_install_asks_even_while_storage_is_still_loading() {
    // Opening Storage starts a status refresh; the menu's Install used to be dropped while
    // that ran, leaving the writer on the Storage page with nothing asked.
    let mut desk = Desk::open(book("menu-install-busy", true), 100, 30);
    desk.app
        .deck
        .use_test_backend(Box::new(Simulated::laptop()));
    desk.app.deck.live_session = true;
    desk.app.deck.installer_available = true;
    desk.menu(&["Power", "Install WrOS to disk"]);
    assert!(desk.app.deck.busy, "opening Storage reads the status");
    wait_system(&mut desk);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::InstallerConfirm);
    assert!(
        desk.shows("▸ Cancel and remain in the live writing session"),
        "{}",
        desk.rows().join("\n")
    );
    assert!(!desk.app.deck.installer_requested);
}

#[test]
fn power_menu_lock_without_a_status_read_returns_to_the_editor() {
    let mut desk = Desk::open(book("menu-lock-no-status", true), 100, 30);
    desk.app
        .deck
        .use_test_backend(Box::new(Simulated::laptop()));
    desk.app.deck.lock_available = true;
    desk.key(KeyCode::Tab);
    let settings_route = route(&desk);
    assert!(desk.app.deck.snapshot.is_none());
    desk.menu(&["Power", "Lock"]);
    assert_eq!(desk.app.overlay, Overlay::None);
    assert_eq!(route(&desk), settings_route);
    assert!(!desk.app.deck.busy, "locking needs no system status read");
    assert!(desk.app.deck.lock_requested);
    desk.app.on_unlocked(0);
    assert_eq!(desk.app.overlay, Overlay::None);
    assert_eq!(desk.app.focus, Focus::Editor);
}

#[test]
fn power_menu_uses_the_settings_confirmations() {
    use wros_sys::PowerAction;

    for (menu, settings, action) in [
        ("Sleep", "Lock and suspend", PowerAction::Suspend),
        (
            "Restart…",
            "Restart · confirmation required",
            PowerAction::Restart,
        ),
        (
            "Shut down…",
            "Shutdown · confirmation required",
            PowerAction::Shutdown,
        ),
    ] {
        let mut desk = Desk::open(book(menu, true), 100, 30);
        desk.app.deck.suspend_available = true;
        desk.app.deck.lock_available = true;
        desk.app
            .deck
            .use_test_backend(Box::new(Simulated::laptop()));
        desk.menu(&["Power", menu]);
        wait_system(&mut desk);
        let confirmation = Overlay::Deck(Page::Power { action, yes: false });
        assert_eq!(desk.app.overlay, confirmation);
        desk.key(KeyCode::Enter);
        assert!(!desk.app.deck.suspend_requested);
        assert!(!desk.app.deck.power_pending);

        system_panel(&mut desk, 2);
        desk.choose(settings);
        assert_eq!(desk.app.overlay, confirmation);
    }
}

#[test]
fn power_sleep_returns_to_the_desk_and_pair_keys_work_after_unlock() {
    use crate::app::outline::DeskView;
    use crate::app::pair::Command;
    use wros_sys::PowerAction;

    let mut desk = Desk::open(book("menu-sleep-returns", true), 100, 30);
    let fixture = tempfile::tempdir().unwrap();
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.app.deck.suspend_available = true;
    desk.app.deck.lock_available = true;
    desk.app
        .deck
        .use_test_backend(Box::new(Simulated::laptop()));
    desk.app.pair.available = true;
    desk.app.pair_command(Command::PairWith(DeskView::Outline));
    desk.press(KeyEvent::new(
        KeyCode::Tab,
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().focus,
        DeskView::Outline
    );

    desk.menu(&["Power", "Sleep"]);
    wait_system(&mut desk);
    let confirmation = Overlay::Deck(Page::Power {
        action: PowerAction::Suspend,
        yes: false,
    });
    assert_eq!(desk.app.overlay, confirmation);
    desk.key(KeyCode::Left);
    desk.key(KeyCode::Enter);
    assert!(desk.app.deck.suspend_requested);
    // Sleep goes back to the writing, like Lock: nothing modal is left over after wake.
    assert_eq!(desk.app.overlay, Overlay::None);

    desk.app.deck.lock_requested = false;
    desk.app.deck.suspend_requested = false;
    desk.app.on_unlocked(0);
    assert_eq!(desk.app.overlay, Overlay::None);
    desk.press(KeyEvent::new(
        KeyCode::Tab,
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(desk.app.pair.saved.as_ref().unwrap().focus, DeskView::Write);
}

#[test]
fn settings_descriptions_are_never_chosen_and_options_show_where_they_lead() {
    let mut desk = Desk::open(book("menu-row-kinds", true), 100, 30);
    desk.app.open_settings();
    desk.draw();
    assert!(desk.shows("▸ Writing ›"), "{}", desk.rows().join("\n"));

    // Backups opens with a description first: the cursor starts on the first option.
    desk.app.deck.shell.nav.open(Route::Backups);
    desk.draw();
    assert!(desk.shows("    No backup operation is running"));
    assert!(!desk.shows("▸ No backup operation is running"));
    desk.key(KeyCode::Up);
    assert!(!desk.shows("▸ No backup operation is running"));

    // Confirmations keep Cancel first; End and Down stop on the last option.
    desk.app.deck.live_session = true;
    desk.app.deck.installer_available = true;
    desk.app.overlay = Overlay::None;
    desk.menu(&["Power", "Install WrOS to disk"]);
    assert!(desk.shows("▸ Cancel and remain in the live writing session"));
    desk.key(KeyCode::End);
    desk.key(KeyCode::Down);
    assert!(desk.shows("▸ Start encrypted WrOS installer on console tty7"));
    assert!(desk.shows("    Retires writing input on tty1"));
    desk.key(KeyCode::Home);
    desk.key(KeyCode::Enter);
    assert!(!desk.app.deck.installer_requested);
}

fn online_backend(status: &str, version: Option<&str>) -> wros_sys::Simulated {
    let mut sim = wros_sys::Simulated::laptop();
    sim.online = Some(wros_sys::OnlineUpdate {
        status: status.into(),
        version: version.map(Into::into),
        installed: Some("0.1.0~rc2".into()),
        needs: None,
        clock: "2001-01-01 00:00".into(),
    });
    sim.fetched = Some("/var/cache/wros-update/online/0123456789abcdef".into());
    sim
}

#[test]
fn online_update_available_alerts_once_and_update_opens_the_existing_review() {
    let mut desk = Desk::open(book("online-update", true), 100, 30);
    desk.app
        .deck
        .use_test_backend(Box::new(online_backend("available", Some("0.1.0~rc3"))));
    // Only an installed appliance session checks; tests and the live session never do.
    desk.app.tick_deck();
    assert!(!desk.app.deck.busy);
    desk.app.deck.online_updates = true;
    // The first check waits for Wi-Fi to come up after login.
    desk.app.tick_deck();
    assert!(
        !desk.app.deck.busy,
        "no check the moment the session starts"
    );
    let first = desk.app.deck.shell.update_flow.online_next.unwrap();
    let wait = first.duration_since(std::time::SystemTime::now()).unwrap();
    assert!(
        wait > std::time::Duration::from_secs(60) && wait <= std::time::Duration::from_secs(120)
    );
    // Never while a keyboard or display preview waits for confirmation.
    desk.app.deck.shell.update_flow.online_next = Some(std::time::SystemTime::now());
    desk.app.open_settings();
    desk.app.deck.shell.warm_preview = Some((
        "token".into(),
        std::time::Instant::now() + std::time::Duration::from_secs(60),
    ));
    desk.app.tick_deck();
    assert!(!desk.app.deck.busy, "no check during a preview");
    desk.app.deck.shell.warm_preview = None;
    desk.app.overlay = Overlay::None;
    desk.app.tick_deck();
    wait_system(&mut desk);
    assert_eq!(
        desk.app.msg,
        "WrOS 0.1.0~rc3 is available · Settings › Updates"
    );
    assert!(desk.app.deck.note.ends_with("WrOS 0.1.0~rc3 is available"));
    desk.app.msg.clear();
    desk.app.tick_deck();
    assert!(!desk.app.deck.busy, "checks at most once a day");
    let next = desk.app.deck.shell.update_flow.online_next.unwrap();
    let wait = next.duration_since(std::time::SystemTime::now()).unwrap();
    assert!(wait > std::time::Duration::from_secs(23 * 3600));
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    assert!(desk.shows("    WrOS 0.1.0~rc3 is available"));
    desk.key(KeyCode::Home);
    desk.choose("Update WrOS to 0.1.0~rc3");
    wait_system(&mut desk);
    wait_system(&mut desk);
    assert_eq!(route(&desk), Route::UpdateReview);
}

#[test]
fn online_update_clock_and_offline_states_never_alert() {
    for (status, text) in [
        (
            "clock",
            "Couldn't check for WrOS updates: this computer's clock may be wrong (it reads 2001-01-01 00:00).",
        ),
        ("unreachable", "Couldn't reach the WrOS update server"),
        ("unpublished", "No WrOS updates have been published yet"),
        (
            "expired",
            "No new WrOS updates known. The server's list is out of date. \
             WrOS will check again later.",
        ),
        ("current", "WrOS is up to date (0.1.0~rc2)"),
    ] {
        let mut desk = Desk::open(book(&format!("online-{status}"), true), 140, 30);
        desk.app
            .deck
            .use_test_backend(Box::new(online_backend(status, None)));
        desk.app.deck.online_updates = true;
        desk.app.deck.shell.update_flow.online_next = Some(std::time::SystemTime::now());
        desk.app.tick_deck();
        wait_system(&mut desk);
        assert!(!desk.app.msg.contains("is available"), "{status}");
        // A failed check tries again within the hour, not tomorrow.
        let wait = desk
            .app
            .deck
            .shell
            .update_flow
            .online_next
            .unwrap()
            .duration_since(std::time::SystemTime::now())
            .unwrap();
        if status == "current" {
            assert!(wait > std::time::Duration::from_secs(23 * 3600));
        } else {
            assert!(wait <= std::time::Duration::from_secs(3600), "{status}");
        }
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        assert!(desk.shows(text), "{status}: {}", desk.rows().join("\n"));
        assert!(!desk.shows("Update WrOS to"));
    }
}

#[test]
fn online_update_names_the_earlier_version_and_offers_no_install() {
    let mut desk = Desk::open(book("online-earlier-update", true), 140, 30);
    let mut sim = online_backend("needs-earlier-update", Some("0.1.0~rc18"));
    let online = sim.online.as_mut().unwrap();
    online.installed = Some("0.1.0~rc16".into());
    online.needs = Some("0.1.0~rc17".into());
    desk.app.deck.use_test_backend(Box::new(sim));
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Check for WrOS updates");
    wait_system(&mut desk);
    assert!(desk.shows("This update needs WrOS 0.1.0~rc17 first."));
    assert!(desk.app.deck.note.contains("install from a WrOS stick"));
    assert!(!desk.shows("Update WrOS to"));
    assert!(!desk.app.msg.contains("is available"));
}

#[test]
fn firmware_for_a_new_device_shows_each_result_in_updates() {
    use wros_sys::{FirmwareResult, FirmwareStatus};

    for (status, packages, text) in [
        (
            FirmwareStatus::Added,
            vec!["ath9k_htc", "rtw88"],
            "Firmware added: ath9k_htc, rtw88. Unplug the device and plug it in again, or restart.",
        ),
        (
            FirmwareStatus::NothingNeeded,
            vec![],
            "This laptop already has the firmware its devices need.",
        ),
        (
            FirmwareStatus::NotInChannel,
            vec!["ath9k_htc"],
            "WrOS's update site doesn't have firmware for this device.",
        ),
        (
            FirmwareStatus::UpdateFirst,
            vec!["rtw88"],
            "Update WrOS first to get the firmware this device needs.",
        ),
        (
            FirmwareStatus::MediaNeeded,
            vec!["rtw88"],
            "Connect to the internet, or plug in a WrOS USB stick, and try again.",
        ),
        (
            FirmwareStatus::NotOnStick,
            vec!["rtw88"],
            "This WrOS USB stick doesn't have the matching firmware. Leave only a stick for this version of WrOS plugged in and try again, or connect to the internet.",
        ),
    ] {
        let mut desk = Desk::open(book(&format!("firmware-{status:?}"), true), 140, 30);
        let mut sim = online_backend("current", None);
        sim.device_firmware = Some(FirmwareResult {
            status,
            packages: packages.into_iter().map(str::to_owned).collect(),
        });
        desk.app.deck.use_test_backend(Box::new(sim));
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        assert!(desk.shows("Firmware for a new device"));
        desk.choose("Firmware for a new device");
        assert!(desk.app.deck.busy);
        assert!(desk.shows("Checking for device firmware"));
        wait_system(&mut desk);
        assert_eq!(
            desk.app.deck.shell.update_flow.last_result.as_deref(),
            Some(text)
        );
        assert!(desk.shows_wrapped(text), "{}", desk.rows().join("\n"));
    }
}

/// A stand-in wros-sync: records each request, answers from `<dir>/<operation>.json`,
/// and on enable writes the book's sync identity as the real helper does.
fn sync_stub(desk: &mut Desk, sync_reply: &str) -> std::path::PathBuf {
    let dir = desk.root.join(".sync-stub");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("wros-sync"),
        "import json, os, sys\nfrom pathlib import Path\n\
         request = json.load(sys.stdin)\nhere = Path(os.environ['STUB_DIR'])\n\
         with open(here / 'log', 'a') as log:\n    log.write(json.dumps(request) + '\\n')\n\
         if request['operation'] == 'enable':\n\
         \x20   (Path(request['project']) / '.grimoire').mkdir(exist_ok=True)\n\
         \x20   (Path(request['project']) / '.grimoire/sync.json').write_text('{}')\n\
         print((here / (request['operation'] + '.json')).read_text())\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("enable.json"),
        r#"{"ok":true,"data":{"status":"enabled","message":"Syncing.","drive_folder":"Book"}}"#,
    )
    .unwrap();
    std::fs::write(dir.join("sync.json"), sync_reply).unwrap();
    let sync = &mut desk.app.deck.shell.backup.sync;
    sync.script = Some(dir.join("wros-sync"));
    sync.env = vec![("STUB_DIR", dir.clone())];
    desk.app.deck.shell.backup.status.google_connected = true;
    dir
}

fn wait_sync(desk: &mut Desk) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        desk.app.tick_deck();
        let sync = &desk.app.deck.shell.backup.sync;
        if (sync.job.is_none() && sync.running.is_none()) || std::time::Instant::now() > end {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    desk.draw();
}

fn sync_log(dir: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(dir.join("log"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn the_project_is_read_again_after_a_sync_gave_a_scene_back_or_was_stopped() {
    let mut desk = Desk::open(book("sync-reread", true), 120, 40);
    std::fs::create_dir_all(desk.root.join(".grimoire")).unwrap();
    std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
    let nothing = r#"{"ok":true,"data":{"status":"synced","uploaded":0,"downloaded":0,"deleted":0,"message":"Synced."}}"#;
    let gave_back = r#"{"ok":true,"data":{"status":"synced","uploaded":1,"downloaded":0,"deleted":0,"changed":["notes/a.md"],"message":"Synced."}}"#;
    let stopped = r#"{"ok":false,"error":"Sync unavailable."}"#;
    for (reply, again) in [(nothing, false), (gave_back, true), (stopped, true)] {
        sync_stub(&mut desk, reply);
        desk.app.tree_stale = false;
        desk.app.request_sync_run(false);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while desk.app.deck.shell.backup.sync.job.is_some() && std::time::Instant::now() < end {
            desk.app.poll_sync(true);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(desk.app.tree_stale, again, "{reply}");
    }
}

#[test]
fn switching_sync_on_enables_the_book_then_syncs_and_shows_the_result() {
    let mut desk = Desk::open(book("sync-on", true), 120, 40);
    let dir = sync_stub(
        &mut desk,
        r#"{"ok":true,"data":{"status":"synced","uploaded":1,"downloaded":2,"deleted":0,"message":"Synced."}}"#,
    );
    desk.app.open_settings();
    desk.app.deck.shell.nav.open(Route::Backups);
    desk.draw();
    assert!(desk.shows("Readable copies in Drive are not encrypted"));
    desk.key(KeyCode::Home);
    desk.choose("Sync this project with Google Drive (readable files)");
    wait_sync(&mut desk);
    wait_sync(&mut desk);
    let ops: Vec<_> = sync_log(&dir)
        .iter()
        .map(|r| r["operation"].clone())
        .collect();
    assert_eq!(ops, ["enable", "sync"]);
    assert!(desk.shows("    Synced "), "{}", desk.rows().join("\n"));
    assert!(desk.shows("1 up, 2 down, 0 deleted"));
    assert!(desk.shows("Stop syncing this project"));
    let next = desk.app.deck.shell.backup.sync.next.unwrap();
    assert!(next > std::time::Instant::now() + std::time::Duration::from_secs(4 * 60));
}

#[test]
fn saves_preserve_the_periodic_sync_deadline_and_the_delete_guard_asks_first() {
    let mut desk = Desk::open(book("sync-guard", true), 120, 40);
    let dir = sync_stub(
        &mut desk,
        r#"{"ok":true,"data":{"status":"confirm","deletes":7,"message":"Stopped: this sync would delete 7 files."}}"#,
    );
    std::fs::create_dir_all(desk.root.join(".grimoire")).unwrap();
    std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
    // Opening a book that syncs runs a sync straight away.
    wait_sync(&mut desk);
    wait_sync(&mut desk);
    assert_eq!(sync_log(&dir).len(), 1);
    desk.app.open_settings();
    desk.app.deck.shell.nav.open(Route::Backups);
    desk.draw();
    assert!(desk.shows("    Stopped: this sync would delete 7 files"));
    desk.key(KeyCode::Home);
    desk.choose("Sync and delete 7 files");
    wait_sync(&mut desk);
    assert_eq!(sync_log(&dir).last().unwrap()["allow_deletes"], true);
    // A save (unsaved words, then none) waits for a pause, leaving the periodic run intact.
    let periodic = std::time::Instant::now() + std::time::Duration::from_secs(300);
    let sync = &mut desk.app.deck.shell.backup.sync;
    sync.next = Some(periodic);
    sync.saw_dirty = true;
    desk.app.tick_deck();
    let next = desk.app.deck.shell.backup.sync.next.unwrap();
    assert_eq!(next, periodic);
}

#[test]
fn switching_projects_saves_and_keeps_the_old_projects_sync_in_the_background() {
    let mut desk = Desk::open(book("sync-close", true), 120, 40);
    let dir = sync_stub(
        &mut desk,
        r#"{"ok":true,"data":{"status":"offline","message":"Drive could not be reached"}}"#,
    );
    std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
    desk.app.focus = Focus::Editor;
    desk.typed("Words saved when closing. ");
    let next = another_book("sync-close-next");
    assert!(desk.app.open_book(&next), "{}", desk.app.msg);
    assert_eq!(desk.app.project.root, next);
    assert!(desk.app.deck.shell.backup.sync.job.is_none());
    assert!(
        std::fs::read_to_string(first_scene(&desk.root))
            .unwrap()
            .contains("Words saved when closing.")
    );
    assert!(desk.app.open_book(&desk.root));
    assert!(desk.app.deck.shell.backup.sync.job.is_some());
    wait_sync(&mut desk);
    let requests = sync_log(&dir);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["project"], desk.root.to_string_lossy().as_ref());
    assert!(
        desk.app
            .deck
            .shell
            .backup
            .sync
            .line()
            .contains("could not be reached")
    );
}

/// Like `sync_stub`, but a project's runs wait while `hold-<its folder name>` exists in
/// the stub folder.
fn held_sync_stub(desk: &mut Desk, sync_reply: &str) -> std::path::PathBuf {
    let dir = sync_stub(desk, sync_reply);
    std::fs::write(
        dir.join("wros-sync"),
        "import json, os, sys, time\nfrom pathlib import Path\n\
         request = json.load(sys.stdin)\nhere = Path(os.environ['STUB_DIR'])\n\
         with open(here / 'log', 'a') as log:\n    log.write(json.dumps(request) + '\\n')\n\
         while (here / ('hold-' + Path(request['project']).name)).exists():\n\
         \x20   time.sleep(0.02)\n\
         print((here / (request['operation'] + '.json')).read_text())\n",
    )
    .unwrap();
    dir
}

fn runs_for(dir: &std::path::Path, root: &std::path::Path) -> usize {
    sync_log(dir)
        .iter()
        .filter(|r| r["project"] == root.to_string_lossy().as_ref())
        .count()
}

/// Hold the first pass after its scan, then publish each pass's snapshot to a fake Drive file.
fn sync_after_scan(tag: &str) -> (Desk, std::path::PathBuf) {
    let mut desk = Desk::open(book(tag, true), 120, 40);
    let dir = sync_stub(
        &mut desk,
        r#"{"ok":true,"data":{"status":"synced","uploaded":1}}"#,
    );
    let scene = first_scene(&desk.root);
    std::fs::write(
        dir.join("scene"),
        scene.strip_prefix(&desk.root).unwrap().to_str().unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("hold-scan"), "").unwrap();
    std::fs::write(
        dir.join("wros-sync"),
        r#"import json, os, sys, time
from pathlib import Path

request = json.load(sys.stdin)
here = Path(os.environ['STUB_DIR'])
active = here / 'active'
try:
    active.touch(exist_ok=False)
except FileExistsError:
    (here / 'overlap').touch()
    raise
try:
    assert request['operation'] == 'sync'
    with open(here / 'log', 'a') as log:
        log.write(json.dumps(request) + '\n')
    snapshot = (Path(request['project']) / (here / 'scene').read_text()).read_bytes()
    (here / 'scanned').touch()
    while (here / 'hold-scan').exists():
        time.sleep(0.02)
    (here / 'drive.md').write_bytes(snapshot)
    print((here / 'sync.json').read_text())
finally:
    active.unlink()
"#,
    )
    .unwrap();
    std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
    desk.app.request_sync_run(false);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !dir.join("scanned").exists() {
        assert!(
            std::time::Instant::now() < end,
            "the first sync never scanned"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    desk.app.focus = Focus::Editor;
    desk.typed("Water at the gate. ");
    (desk, dir)
}

#[test]
fn switching_projects_uploads_an_edit_saved_after_the_running_sync_scanned() {
    let (mut desk, dir) = sync_after_scan("switch-after-scan");
    let next = another_book("switch-after-scan-next");
    assert!(desk.app.open_book(&next), "{}", desk.app.msg);
    let saved = std::fs::read_to_string(first_scene(&desk.root)).unwrap();
    assert!(saved.contains("Water at the gate."));
    std::fs::remove_file(dir.join("hold-scan")).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let drive = dir.join("drive.md");
    while !std::fs::read_to_string(&drive).is_ok_and(|text| text == saved) {
        assert!(
            std::time::Instant::now() < end,
            "the saved edit never reached Drive"
        );
        desk.app.tick_deck();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_ne!(
        desk.app.project.root, desk.root,
        "the project stayed shelved"
    );
    assert_eq!(runs_for(&dir, &desk.root), 2);
}

#[test]
fn a_projects_sync_passes_do_not_overlap_when_switched_away_and_reopened() {
    let (mut desk, dir) = sync_after_scan("switch-sync-serial");
    let next = another_book("switch-sync-serial-next");
    let root = desk.root.clone();
    let first = |desk: &Desk| {
        desk.app
            .deck
            .shell
            .backup
            .sync
            .job
            .as_ref()
            .unwrap()
            .result
            .clone()
    };
    let running = first(&desk);
    assert!(desk.app.open_book(&next), "{}", desk.app.msg);
    desk.app.tick_deck();
    assert!(desk.app.open_book(&root), "{}", desk.app.msg);
    desk.app.request_sync_run(false);
    desk.app.tick_deck();
    assert!(std::rc::Rc::ptr_eq(&running, &first(&desk)));
    assert_eq!(runs_for(&dir, &root), 1, "the first pass is still held");
    std::fs::remove_file(dir.join("hold-scan")).unwrap();
    wait_sync(&mut desk);
    assert_eq!(runs_for(&dir, &root), 2);
    assert!(!dir.join("overlap").exists());
    assert_eq!(
        std::fs::read(dir.join("drive.md")).unwrap(),
        std::fs::read(first_scene(&root)).unwrap()
    );
}

#[test]
fn quitting_waits_for_an_edit_saved_after_the_running_sync_scanned() {
    let (mut desk, dir) = sync_after_scan("quit-after-scan");
    desk.ctrl('q');
    assert!(!desk.left);
    assert!(!desk.armed);
    std::fs::remove_file(dir.join("hold-scan")).unwrap();
    wait_sync(&mut desk);
    desk.ctrl('q');
    assert!(desk.left, "{}", desk.app.msg);
    assert_eq!(runs_for(&dir, &desk.root), 2);
    assert_eq!(
        std::fs::read(dir.join("drive.md")).unwrap(),
        std::fs::read(first_scene(&desk.root)).unwrap()
    );
}

#[test]
fn closing_the_display_finishes_a_queued_final_sync() {
    let (mut desk, dir) = sync_after_scan("close-after-scan");
    assert!(desk.app.prepare_sync_after_close());
    std::fs::remove_file(dir.join("hold-scan")).unwrap();
    desk.app
        .finish_sync_after_close(Instant::now() + Duration::from_secs(60));
    assert_eq!(runs_for(&dir, &desk.root), 2);
    assert_eq!(
        std::fs::read(dir.join("drive.md")).unwrap(),
        std::fs::read(first_scene(&desk.root)).unwrap()
    );
}

/// What the project's plain copies say.
fn plain_copies(root: &std::path::Path) -> String {
    let mut left = vec![root.join("typst/manuscript")];
    let mut said = String::new();
    while let Some(at) = left.pop() {
        if at.is_dir() {
            left.extend(std::fs::read_dir(at).unwrap().map(|e| e.unwrap().path()));
        } else {
            said.push_str(&std::fs::read_to_string(at).unwrap_or_default());
        }
    }
    said
}

/// A syncing project whose book file has taken in the folder. The stand-in helper notes what
/// the plain copies say each time it runs.
fn with_book_file(tag: &str) -> (Desk, std::path::PathBuf) {
    let root = book(tag, true);
    crate::book_file::give(&root).unwrap();
    std::fs::write(root.join(".grimoire/sync.json"), "{}").unwrap();
    let mut text = std::fs::read_to_string(first_scene(&root)).unwrap();
    text.push_str("\n\nThe book is open.\n");
    std::fs::write(first_scene(&root), text).unwrap();
    let mut desk = Desk::open(root, 120, 40);
    let dir = sync_stub(&mut desk, r#"{"ok":true,"data":{"status":"synced"}}"#);
    std::fs::write(
        dir.join("wros-sync"),
        r#"import json, os, sys, time
from pathlib import Path

request = json.load(sys.stdin)
here = Path(os.environ['STUB_DIR'])
(here / 'began').touch()
while (here / 'hold-sync').exists():
    time.sleep(0.02)
copies = sorted(Path(request['project']).glob('typst/manuscript/**/*.typ'))
said = '\n'.join(copy.read_text(encoding='utf-8') for copy in copies)
(here / 'copies').write_text(said, encoding='utf-8')
with open(here / 'log', 'a') as log:
    log.write(json.dumps(request) + '\n')
print((here / 'sync.json').read_text())
"#,
    )
    .unwrap();
    desk.app.book_file = crate::book_file::BookFile::start(&desk.root);
    let end = Instant::now() + Duration::from_secs(60);
    while !plain_copies(&desk.root).contains("The book is open.") {
        assert!(Instant::now() < end, "the book never took in the folder");
        std::thread::sleep(Duration::from_millis(20));
    }
    (desk, dir)
}

/// The book file, once the app's thread has let go of it.
fn book_let_go(root: &std::path::Path) -> grimoire_book::store::Store {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        match grimoire_book::store::Store::open(root) {
            Ok(store) => return store,
            Err(e) => assert!(Instant::now() < end, "{e:#}"),
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// An older version from Scene history is in the book file too, also after the project was closed.
#[test]
fn a_restored_version_is_in_the_book_file() {
    let (mut desk, _dir) = with_book_file("restored-in-the-book");
    let scene = first_scene(&desk.root);
    let now = "Wren lit the lamp.\n";
    grimoire_core::history::snapshot(&desk.root, &scene, now, None).unwrap();
    assert!(!plain_copies(&desk.root).contains("Wren lit the lamp."));
    desk.app.run_action(palette::Action::History);
    desk.key(KeyCode::Enter);
    assert!(desk.app.prepare_sync_after_close(), "{}", desk.app.msg);
    let end = Instant::now() + Duration::from_secs(60);
    desk.app.finish_sync_after_close(end);
    assert_eq!(std::fs::read_to_string(&scene).unwrap(), now);
    drop(desk.app.book_file.take());
    drop(book_let_go(&desk.root));
    let copies = plain_copies(&desk.root);
    assert!(copies.contains("Wren lit the lamp."), "{copies}");
    assert!(!copies.contains("The book is open."), "{copies}");

    // What the book file says goes into the folder when the project opens again.
    let _book = crate::book_file::BookFile::start(&desk.root);
    let project = project::Project::load(&desk.root).unwrap();
    let node = project.nodes.iter().find(|n| n.path == scene).unwrap();
    assert_eq!(node.body, now);
}

#[test]
fn closing_takes_the_last_words_into_the_book_before_the_final_sync() {
    for already_syncing in [false, true] {
        let (mut desk, dir) = with_book_file(&format!("close-book-first-{already_syncing}"));
        // The book's thread can't get at its file for a moment.
        drop(desk.app.book_file.take());
        let held = book_let_go(&desk.root);
        desk.app.book_file = crate::book_file::BookFile::start(&desk.root);
        let hold = dir.join("hold-sync");
        if already_syncing {
            std::fs::write(&hold, "").unwrap();
            desk.app.request_sync_run(false);
            let end = Instant::now() + Duration::from_secs(60);
            while !dir.join("began").exists() {
                assert!(Instant::now() < end, "the first sync never began");
                desk.app.poll_sync(true);
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        desk.app.focus = Focus::Editor;
        desk.typed("Water at the gate. ");
        assert!(desk.app.prepare_sync_after_close());
        let _ = std::fs::remove_file(&hold);
        let mut finish = |secs| {
            let end = Instant::now() + Duration::from_secs(secs);
            desk.app.finish_sync_after_close(end);
            runs_for(&dir, &desk.root)
        };
        let early = finish(3);
        drop(held);
        assert_eq!(early, usize::from(already_syncing), "it didn't wait");
        finish(60);
        let runs = 1 + usize::from(already_syncing);
        assert_eq!(runs_for(&dir, &desk.root), runs);
        let sent = std::fs::read_to_string(dir.join("copies")).unwrap();
        assert!(sent.contains("Water at the gate."), "{sent}");
    }
}

#[test]
fn switching_projects_takes_the_last_words_into_the_book_before_the_final_sync() {
    let (mut desk, dir) = with_book_file("switch-book-first");
    let old = desk.root.clone();
    // The book's thread can't get at its file for a moment.
    drop(desk.app.book_file.take());
    let held = book_let_go(&old);
    desk.app.book_file = crate::book_file::BookFile::start(&old);
    desk.app.focus = Focus::Editor;
    desk.typed("Water at the gate. ");
    let next = another_book("switch-book-first-next");
    assert!(desk.app.open_book(&next), "{}", desk.app.msg);
    std::thread::sleep(Duration::from_secs(1));
    let early = runs_for(&dir, &old);
    drop(held);
    assert_eq!(early, 0, "the sync didn't wait for the book");
    let end = Instant::now() + Duration::from_secs(60);
    while runs_for(&dir, &old) == 0 {
        assert!(Instant::now() < end, "the last sync never ran");
        std::thread::sleep(Duration::from_millis(20));
    }
    let sent = std::fs::read_to_string(dir.join("copies")).unwrap();
    assert!(sent.contains("Water at the gate."), "{sent}");
}

#[test]
fn what_a_sync_brings_down_is_taken_into_the_book_after_the_usual_wait() {
    let (mut desk, dir) = with_book_file("sync-into-book");
    // As the helper leaves them.
    let mut text = std::fs::read_to_string(first_scene(&desk.root)).unwrap();
    text.push_str("\n\nWritten on Drive.\n");
    std::fs::write(first_scene(&desk.root), text).unwrap();
    std::fs::write(desk.root.join("dictionary.txt"), "Quillon\n").unwrap();
    std::fs::write(
        dir.join("sync.json"),
        r#"{"ok":true,"data":{"status":"synced","downloaded":2}}"#,
    )
    .unwrap();
    desk.app.request_sync_run(false);
    let end = Instant::now() + Duration::from_secs(60);
    while desk.app.deck.shell.backup.sync.job.is_some() && Instant::now() < end {
        desk.app.poll_sync(true);
        std::thread::sleep(Duration::from_millis(20));
    }
    desk.app
        .tick_book_file(Instant::now() + Duration::from_secs(60));
    drop(desk.app.book_file.take());
    let taken = book_let_go(&desk.root).book.working();
    let words = taken.words().join(" ");
    assert!(words.contains("Written on Drive."), "{words}");
    assert_eq!(
        taken.files.get("dictionary.txt").map(String::as_str),
        Some("Quillon\n")
    );
}

#[test]
fn new_and_deleted_scenes_are_taken_into_the_book_after_the_usual_wait() {
    let (mut desk, _) = with_book_file("tree-into-book");
    let scene = first_scene(&desk.root);
    std::fs::write(scene.with_file_name("08-The-Door.md"), "A door opens.\n").unwrap();
    std::fs::remove_file(&scene).unwrap();
    // Every change to the outline ends with this.
    desk.app.reload_tree().unwrap();
    desk.app
        .tick_book_file(Instant::now() + Duration::from_secs(60));
    drop(desk.app.book_file.take());
    let words = book_let_go(&desk.root).book.working().words().join(" ");
    assert!(words.contains("A door opens."), "{words}");
    assert!(!words.contains("The book is open."), "{words}");
}

#[test]
fn a_scene_changed_by_another_program_is_taken_into_the_book_after_the_usual_wait() {
    let (mut desk, _) = with_book_file("outside-into-book");
    let scene = first_scene(&desk.root);
    std::fs::write(&scene, "Written by another program.\n").unwrap();
    // It has to be the same twice: the other program may still be writing.
    desk.app.look_at_the_disk();
    desk.app.look_at_the_disk();
    desk.app
        .tick_book_file(Instant::now() + Duration::from_secs(60));
    drop(desk.app.book_file.take());
    let words = book_let_go(&desk.root).book.working().words().join(" ");
    assert!(words.contains("Written by another program."), "{words}");
}

#[test]
fn shutdown_waits_for_the_shelved_projects_follow_up() {
    use wros_sys::{PowerAction, Request};

    let (mut desk, dir) = sync_after_scan("shutdown-after-scan");
    assert!(
        desk.app
            .open_book(&another_book("shutdown-after-scan-next"))
    );
    let calls = record_widget_requests(&mut desk);
    let requested = || {
        calls
            .lock()
            .unwrap()
            .contains(&Request::Power(PowerAction::Shutdown))
    };
    desk.app.overlay = Overlay::Deck(Page::Power {
        action: PowerAction::Shutdown,
        yes: true,
    });
    desk.key(KeyCode::Enter);
    assert!(desk.app.deck.power_wait.is_some());
    assert!(!requested());
    std::fs::remove_file(dir.join("hold-scan")).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !requested() {
        assert!(std::time::Instant::now() < end, "shutdown did not proceed");
        desk.app.tick_deck();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(runs_for(&dir, &desk.root), 2);
    assert_eq!(
        std::fs::read(dir.join("drive.md")).unwrap(),
        std::fs::read(first_scene(&desk.root)).unwrap()
    );
}

/// Switch from a syncing project, whose final sync is held, to another; `next_syncs` says
/// whether that one syncs too. Returns the stub folder and the old project's hold file.
fn switch_away_while_syncing(
    tag: &str,
    reply: &str,
    next_syncs: bool,
) -> (Desk, std::path::PathBuf, std::path::PathBuf) {
    let mut desk = Desk::open(book(tag, true), 120, 40);
    let dir = held_sync_stub(&mut desk, reply);
    let hold = dir.join(format!(
        "hold-{}",
        desk.root.file_name().unwrap().to_string_lossy()
    ));
    std::fs::write(&hold, "").unwrap();
    std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
    desk.app.focus = Focus::Editor;
    desk.typed("Words saved when switching. ");
    let next = another_book(&format!("{tag}-next"));
    if next_syncs {
        std::fs::write(next.join(".grimoire/sync.json"), "{}").unwrap();
    }
    assert!(desk.app.open_book(&next), "{}", desk.app.msg);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while runs_for(&dir, &desk.root) == 0 && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(
        runs_for(&dir, &desk.root),
        1,
        "the old project's final sync started"
    );
    (desk, dir, hold)
}

/// A project goes while its last sync runs, and another one gets its folder's
/// name. What the sync said isn't about that one.
#[test]
fn a_deleted_projects_sync_says_nothing_about_the_next_one_there() {
    let (mut desk, _, hold) = switch_away_while_syncing(
        "delete-shelved",
        r#"{"ok":true,"data":{"status":"offline","message":"Drive could not be reached"}}"#,
        false,
    );
    let old = desk.root.clone();
    let refused = desk.app.delete_book(&old);
    let why = refused.unwrap_err();
    assert!(why.contains("still syncing"), "{why}");
    assert!(first_scene(&old).is_file());
    std::fs::remove_file(hold).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.shell.backup.shelved_sync_running().is_some() {
        assert!(std::time::Instant::now() < end, "it never finished");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    desk.app.delete_book(&old).unwrap();
    assert!(!old.exists());
    assert_eq!(book("delete-shelved", true), old);
    assert!(desk.app.open_book(&old), "{}", desk.app.msg);
    assert_eq!(desk.app.deck.shell.backup.sync.line(), "Not synced yet");
    desk.app.tick_deck();
    assert_eq!(desk.app.deck.shell.backup.sync.line(), "Not synced yet");
}

#[test]
fn restart_after_switching_projects_waits_for_the_previous_projects_sync() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, PowerAction, Reply, Request, Simulated};
    struct Recorded(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Recorded {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    let (mut desk, dir, hold) = switch_away_while_syncing(
        "power-shelved",
        r#"{"ok":true,"data":{"status":"offline","message":"Drive could not be reached"}}"#,
        false,
    );
    let calls = Arc::new(Mutex::new(Vec::new()));
    desk.app
        .deck
        .use_test_backend(Box::new(Recorded(calls.clone(), Simulated::laptop())));
    let asked = |calls: &Arc<Mutex<Vec<Request>>>| {
        calls
            .lock()
            .unwrap()
            .contains(&Request::Power(PowerAction::Restart))
    };
    desk.app.overlay = Overlay::Deck(Page::Power {
        action: PowerAction::Restart,
        yes: true,
    });
    desk.key(KeyCode::Enter);
    for _ in 0..10 {
        desk.app.tick_deck();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        !asked(&calls),
        "no restart while the previous project syncs"
    );
    assert!(desk.app.deck.power_wait.is_some());
    assert!(
        desk.app.msg.contains("previous project's sync"),
        "{}",
        desk.app.msg
    );
    std::fs::remove_file(&hold).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !asked(&calls) && std::time::Instant::now() < end {
        desk.app.tick_deck();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(asked(&calls), "goes ahead by itself once that sync ends");
    assert_eq!(sync_log(&dir).len(), 1);
}

#[test]
fn quitting_after_a_switch_waits_for_the_previous_projects_sync_and_keeps_its_reply() {
    let (mut desk, dir, hold) = switch_away_while_syncing(
        "quit-shelved",
        r#"{"ok":true,"data":{"status":"offline","message":"Drive could not be reached"}}"#,
        false,
    );
    desk.ctrl('q');
    assert!(!desk.left);
    assert!(desk.app.msg.contains("Still syncing"), "{}", desk.app.msg);
    desk.ctrl('q');
    assert!(!desk.left, "a second press must not cancel that sync");
    assert!(!desk.armed);
    std::fs::remove_file(&hold).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.shell.backup.shelved_sync_running().is_some()
        && std::time::Instant::now() < end
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    desk.app.tick_deck();
    assert!(
        desk.app
            .deck
            .shell
            .notices
            .iter()
            .any(|n| n.contains("could not be reached") && n.contains("syncs again")),
        "an unfinished sync of a project not open is said"
    );
    // Its reply is still handled when that project reopens.
    assert!(desk.app.open_book(&desk.root), "{}", desk.app.msg);
    desk.app.tick_deck();
    assert!(
        desk.app
            .deck
            .shell
            .backup
            .sync
            .line()
            .contains("could not be reached")
    );
    assert_eq!(sync_log(&dir).len(), 1);
}

#[test]
fn quitting_a_syncing_project_while_the_previous_one_syncs_runs_its_final_sync_once() {
    let (mut desk, dir, hold) = switch_away_while_syncing(
        "quit-both",
        r#"{"ok":true,"data":{"status":"synced"}}"#,
        true,
    );
    let here = desk.app.project.root.clone();
    wait_sync(&mut desk);
    let before = runs_for(&dir, &here);
    desk.ctrl('q');
    assert!(!desk.left);
    wait_sync(&mut desk);
    for _ in 0..3 {
        desk.ctrl('q');
        assert!(!desk.left, "the previous project still syncs");
        assert!(!desk.armed);
        assert!(desk.app.msg.contains("Still syncing"), "{}", desk.app.msg);
        wait_sync(&mut desk);
    }
    assert_eq!(
        runs_for(&dir, &here),
        before + 1,
        "one final sync of the open project, not one per press"
    );
    std::fs::remove_file(&hold).unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.shell.backup.shelved_sync_running().is_some()
        && std::time::Instant::now() < end
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    desk.ctrl('q');
    assert!(desk.left, "{}", desk.app.msg);
    assert_eq!(runs_for(&dir, &here), before + 1);
}

#[test]
fn quitting_waits_for_a_final_sync_without_arming_force_quit() {
    let mut desk = Desk::open(book("sync-quit", true), 120, 40);
    let dir = sync_stub(&mut desk, r#"{"ok":true,"data":{"status":"synced"}}"#);
    std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
    desk.ctrl('q');
    assert!(!desk.left);
    assert!(!desk.armed);
    desk.ctrl('q');
    assert!(!desk.left, "a second press must not cancel the final sync");
    assert!(!desk.armed);
    wait_sync(&mut desk);
    desk.ctrl('q');
    assert!(desk.left);
    assert_eq!(sync_log(&dir).len(), 1);
}

#[test]
fn edits_during_a_final_sync_need_another_run_before_quitting() {
    let mut desk = Desk::open(book("sync-quit-edit", true), 120, 40);
    let dir = sync_stub(&mut desk, r#"{"ok":true,"data":{"status":"synced"}}"#);
    std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
    assert!(!desk.app.try_quit());
    desk.app.focus = Focus::Editor;
    desk.typed("More words while the final sync runs. ");
    wait_sync(&mut desk);
    assert!(!desk.app.try_quit());
    wait_sync(&mut desk);
    assert!(desk.app.try_quit());
    assert_eq!(sync_log(&dir).len(), 2);
}

#[test]
fn power_actions_sync_first_and_sleep_never_waits_to_lock() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, PowerAction, Reply, Request, Simulated};
    struct Recorded(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Recorded {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }

    for action in [
        PowerAction::Suspend,
        PowerAction::Shutdown,
        PowerAction::Restart,
    ] {
        let mut desk = Desk::open(book(&format!("sync-power-{action:?}"), true), 120, 40);
        let calls = Arc::new(Mutex::new(Vec::new()));
        desk.app
            .deck
            .use_test_backend(Box::new(Recorded(calls.clone(), Simulated::laptop())));
        desk.app.deck.lock_available = true;
        desk.app.deck.suspend_available = true;
        let dir = sync_stub(&mut desk, r#"{"ok":true,"data":{"status":"offline"}}"#);
        std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
        desk.app.focus = Focus::Editor;
        desk.typed("Words saved before power. ");
        desk.app.overlay = Overlay::Deck(Page::Power {
            action: action.clone(),
            yes: true,
        });
        desk.key(KeyCode::Enter);
        assert!(
            std::fs::read_to_string(first_scene(&desk.root))
                .unwrap()
                .contains("Words saved before power.")
        );
        if action == PowerAction::Suspend {
            // A lock never waits for the network: it is armed at once, and the final
            // sync runs alongside.
            assert!(desk.app.deck.lock_requested && desk.app.deck.suspend_requested);
            wait_sync(&mut desk);
            assert_eq!(sync_log(&dir).len(), 1);
            continue;
        }
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::Power(_)))
                || sync_log(&dir).len() == 1,
            "no power request before the final sync"
        );
        assert!(!desk.app.deck.lock_requested);
        wait_sync(&mut desk);
        assert_eq!(sync_log(&dir).len(), 1);
        desk.app.tick_deck();
        wait_system(&mut desk);
        assert!(
            calls
                .lock()
                .unwrap()
                .contains(&Request::Power(action.clone())),
            "goes ahead by itself once the final sync ends, no second Enter (#168)"
        );
        assert_eq!(sync_log(&dir).len(), 1, "offline must not prevent leaving");
    }
}

#[test]
fn a_restart_waits_for_files_the_final_sync_brought_then_goes_ahead() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, PowerAction, Reply, Request, Simulated};
    struct Recorded(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Recorded {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    let mut desk = Desk::open(book("power-after-download", true), 120, 40);
    let calls = Arc::new(Mutex::new(Vec::new()));
    desk.app
        .deck
        .use_test_backend(Box::new(Recorded(calls.clone(), Simulated::laptop())));
    let dir = sync_stub(
        &mut desk,
        r#"{"ok":true,"data":{"status":"synced","downloaded":1,"changed":["notes/new.md"]}}"#,
    );
    std::fs::write(desk.root.join(".grimoire/sync.json"), "{}").unwrap();
    desk.app.overlay = Overlay::Deck(Page::Power {
        action: PowerAction::Restart,
        yes: true,
    });
    desk.key(KeyCode::Enter);
    wait_sync(&mut desk);
    assert_eq!(sync_log(&dir).len(), 1);
    desk.app.tick_deck();
    assert!(
        desk.app.deck.power_wait.is_some(),
        "waits for the book to be re-read, not 'unsaved buffers' (#168): {}",
        desk.app.deck.note
    );
    desk.app.sync_tick(); // re-reads the book
    desk.app.tick_deck();
    wait_system(&mut desk);
    assert!(
        calls
            .lock()
            .unwrap()
            .contains(&Request::Power(PowerAction::Restart)),
        "{}",
        desk.app.deck.note
    );
}

#[test]
fn sleep_waits_for_a_backup_but_never_for_a_sync() {
    use wros_sys::PowerAction;

    let mut desk = Desk::open(book("sleep-waits", true), 100, 30);
    desk.app.deck.simulate();
    desk.app.deck.lock_available = true;
    desk.app.deck.suspend_available = true;
    // A running sync: sleep locks at once (the lock never waits for the network).
    desk.app.deck.shell.backup.sync.job = Some(crate::backup_service::Job::running_for_test(None));
    assert!(desk.app.request_suspend());
    assert!(desk.app.deck.lock_requested && desk.app.deck.suspend_requested);
    desk.app.deck.lock_requested = false;
    desk.app.deck.suspend_requested = false;
    desk.app.deck.shell.backup.sync.job = None;

    // A running backup, from the power menu: wait, say so, then sleep by itself.
    desk.app.deck.shell.backup.job = Some(crate::backup_service::Job::running_for_test(None));
    desk.app.overlay = Overlay::Deck(Page::Power {
        action: PowerAction::Suspend,
        yes: true,
    });
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    assert!(!desk.app.deck.lock_requested, "not while the backup runs");
    assert!(
        desk.app
            .msg
            .contains("Going to sleep when the backup finishes"),
        "{}",
        desk.app.msg
    );
    desk.app.deck.shell.backup.job = None;
    desk.app.tick_deck();
    assert!(desk.app.deck.lock_requested && desk.app.deck.suspend_requested);
    assert!(desk.app.deck.power_wait.is_none());
}

#[test]
fn going_back_to_writing_cancels_a_waiting_restart() {
    use wros_sys::PowerAction;

    let mut desk = Desk::open(book("power-wait-typing", true), 100, 30);
    desk.app.deck.simulate();
    desk.app.deck.shell.backup.sync.job = Some(crate::backup_service::Job::running_for_test(None));
    desk.app.overlay = Overlay::Deck(Page::Power {
        action: PowerAction::Restart,
        yes: true,
    });
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    assert!(desk.app.deck.power_wait.is_some());
    assert!(desk.app.msg.contains("Restarting when the sync finishes"));
    desk.app.overlay = Overlay::None;
    desk.app.focus = Focus::Editor;
    desk.typed("One more line. ");
    desk.app.tick_deck();
    assert!(desk.app.deck.power_wait.is_none());
    assert!(
        desk.app
            .msg
            .contains("Restarting cancelled: you went back to writing.")
    );
    desk.app.deck.shell.backup.sync.job = None;
    desk.app.tick_deck();
    assert!(!desk.app.deck.busy, "nothing restarts");
}

/// A scene changed in WrOS and in Drive since `base`, with Drive's version parked
/// beside it by a sync, as `wros-sync` leaves it. Returns (scene, parked copy).
fn parked_drive_edit(
    root: &std::path::Path,
    base: &str,
    mine: &str,
    theirs: &str,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    crate::sync_service::Pending,
) {
    let scene = first_scene(root);
    std::fs::write(&scene, mine).unwrap();
    let stem = scene.file_stem().unwrap().to_string_lossy().into_owned();
    let parked = scene.with_file_name(format!("{stem} (from Drive, 2026-11-02 09-30).md"));
    std::fs::write(&parked, theirs).unwrap();
    let merge_base = root.join(".sync-merge-base.md");
    std::fs::write(&merge_base, base).unwrap();
    let relative =
        |p: &std::path::Path| p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
    let pending = crate::sync_service::Pending {
        path: relative(&scene),
        parked: relative(&parked),
        merge_base: Some(merge_base.to_string_lossy().into_owned()),
    };
    (scene, parked, pending)
}

#[test]
fn a_drive_edit_to_other_paragraphs_merges_itself_without_moving_the_screen() {
    let root = book("sync-automerge", true);
    let (scene, parked, pending) = parked_drive_edit(
        &root,
        "---\ntitle: Scene One\n---\n\nFirst.\n\nSecond.\n",
        "---\ntitle: Scene One\n---\n\nFirst, mine.\n\nSecond.\n",
        "---\ntitle: Scene One\n---\n\nFirst.\n\nSecond, theirs.\n",
    );
    let mut desk = Desk::open(root, 120, 40);
    desk.app.open_settings();
    desk.app.deck.shell.backup.sync.pending = vec![pending];
    desk.app.tick_deck();
    desk.draw();
    assert_eq!(
        std::fs::read_to_string(&scene).unwrap(),
        "---\ntitle: Scene One\n---\n\nFirst, mine.\n\nSecond, theirs.\n",
        "{}",
        desk.app.msg
    );
    assert!(!parked.exists(), "the parked copy goes to the trash");
    assert!(
        desk.app.msg.contains("merged Drive's edits"),
        "{}",
        desk.app.msg
    );
    assert_eq!(desk.app.overlay, Overlay::Deck(Page::Settings));
    assert!(desk.app.deck.shell.backup.sync.pending.is_empty());
}

#[test]
fn a_clash_waits_for_the_writer_and_merges_paragraph_by_paragraph() {
    let root = book("sync-clash", true);
    let (scene, parked, pending) = parked_drive_edit(
        &root,
        "---\ntitle: Scene One\n---\n\nFirst.\n\nSecond.\n",
        "---\ntitle: Scene One\n---\n\nFirst, mine.\n\nSecond.\n",
        "---\ntitle: Scene One\n---\n\nFirst, theirs.\n\nSecond, theirs.\n",
    );
    let mut desk = Desk::open(root, 120, 40);
    desk.app.deck.shell.backup.sync.pending = vec![pending];
    desk.app.tick_deck();
    assert!(parked.exists(), "a clash never settles itself");
    assert!(desk.app.msg.contains("needs merging"), "{}", desk.app.msg);
    desk.app.open_conflicts();
    desk.key(KeyCode::Enter);
    desk.draw();
    assert!(desk.shows("Merge paragraph by paragraph"));
    desk.key(KeyCode::Char('4'));
    desk.draw();
    assert!(desk.shows("Clash 1 of 1"), "{}", desk.rows().join("\n"));
    assert!(desk.shows("First, mine.") && desk.shows("First, theirs."));
    desk.key(KeyCode::Char('3'));
    assert_eq!(
        std::fs::read_to_string(&scene).unwrap(),
        "---\ntitle: Scene One\n---\n\nFirst, mine.\n\nFirst, theirs.\n\nSecond, theirs.\n"
    );
    assert!(!parked.exists());
    desk.ctrl('z');
    assert_eq!(
        std::fs::read_to_string(&scene).unwrap(),
        "---\ntitle: Scene One\n---\n\nFirst, mine.\n\nSecond.\n"
    );
}

/// *Forget history* took the text that both had, and sync hasn't run since.
#[test]
fn a_clash_without_its_shared_text_isnt_offered_to_merge() {
    let root = book("sync-clash-forgotten", true);
    let (scene, parked, pending) =
        parked_drive_edit(&root, "First.\n", "First, mine.\n", "First, theirs.\n");
    std::fs::remove_file(pending.merge_base.as_ref().unwrap()).unwrap();
    let mut desk = Desk::open(root, 120, 40);
    desk.app.deck.shell.backup.sync.pending = vec![pending];
    desk.app.tick_deck();
    desk.app.open_conflicts();
    desk.key(KeyCode::Enter);
    desk.draw();
    assert!(!desk.shows("Merge paragraph by paragraph"));
    desk.key(KeyCode::Char('1'));
    let said = std::fs::read_to_string(&scene).unwrap();
    assert!(said.contains("First, theirs."), "{said}");
    assert!(!parked.exists());
}

#[test]
fn a_long_clash_scrolls_each_version_and_marks_the_words_that_differ() {
    let root = book("sync-long-clash", true);
    let long = "The rain kept on. ".repeat(80);
    let (scene, _, pending) = parked_drive_edit(
        &root,
        "---\ntitle: Scene One\n---\n\nFirst.\n",
        &format!("---\ntitle: Scene One\n---\n\n{long}It ended mine.\n"),
        &format!("---\ntitle: Scene One\n---\n\n{long}It ended theirs.\n"),
    );
    let mut desk = Desk::open(root, 120, 40);
    desk.app.deck.shell.backup.sync.pending = vec![pending];
    desk.app.tick_deck();
    desk.app.open_conflicts();
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Char('4'));
    assert!(desk.shows("Clash 1 of 1"), "{}", desk.rows().join("\n"));
    // Each paragraph wraps in full; where they differ is below what fits.
    assert!(desk.shows("lines 1–"), "{}", desk.rows().join("\n"));
    assert!(!desk.shows("ended mine") && !desk.shows("theirs."));
    desk.key(KeyCode::End);
    assert!(desk.shows("ended mine") && !desk.shows("theirs."));
    desk.key(KeyCode::Tab);
    desk.key(KeyCode::End);
    assert!(desk.shows("ended mine") && desk.shows("theirs."));
    // Only the words that differ are marked.
    let marked = |desk: &Desk, word: &str| {
        let rows = desk.rows();
        let y = rows.iter().position(|r| r.contains(word)).unwrap();
        let x = rows[y][..rows[y].find(word).unwrap()].chars().count();
        let cell = &desk.term.backend().buffer()[(x as u16, y as u16)];
        cell.modifier.contains(ratatui::style::Modifier::UNDERLINED)
    };
    assert!(marked(&desk, "theirs.") && marked(&desk, "mine."));
    assert!(!marked(&desk, "It ended mine"));
    // The wheel scrolls the version under the pointer.
    let (yours, _) = desk.app.merge_panes.get()[0];
    desk.app.on_scroll(yours.x + 4, yours.y + 1, false);
    desk.draw();
    assert!(!desk.shows("ended mine") && desk.shows("theirs."));
    desk.key(KeyCode::Char('2'));
    assert!(
        std::fs::read_to_string(&scene)
            .unwrap()
            .ends_with("It ended theirs.\n")
    );
}

#[test]
fn a_manual_drive_merge_keeps_unsaved_words_when_the_writer_chooses_mine() {
    let root = book("sync-merge-unsaved", true);
    let (scene, parked, pending) = parked_drive_edit(
        &root,
        "---\ntitle: Scene One\n---\n\nFirst.\n\nSecond.\n",
        "---\ntitle: Scene One\n---\n\nFirst, mine.\n\nSecond.\n",
        "---\ntitle: Scene One\n---\n\nFirst, theirs.\n\nSecond, theirs.\n",
    );
    let mut desk = Desk::open(root, 120, 40);
    desk.app.deck.shell.backup.sync.pending = vec![pending];
    // The conflict screen opens the original scene, even when the parked copy
    // sorted first on launch. Return to it and type before autosave runs.
    desk.app.open_conflicts();
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);
    assert_eq!(
        desk.app
            .open
            .map(|i| desk.app.project.nodes[i].path.clone()),
        Some(scene.clone())
    );
    desk.app.focus = Focus::Editor;
    desk.typed("Unsaved words. ");
    assert!(desk.app.project.dirty_count() > 0);
    assert!(
        !std::fs::read_to_string(&scene)
            .unwrap()
            .contains("Unsaved words.")
    );
    desk.app.open_conflicts();
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Char('4'));
    assert!(desk.shows("Unsaved words."), "{}", desk.rows().join("\n"));
    desk.key(KeyCode::Char('1'));
    assert_eq!(
        std::fs::read_to_string(&scene).unwrap(),
        "---\ntitle: Scene One\n---\n\nUnsaved words. First, mine.\n\nSecond, theirs.\n"
    );
    assert!(!parked.exists());
    desk.app.focus = Focus::Tree;
    desk.ctrl('z');
    assert_eq!(
        std::fs::read_to_string(&scene).unwrap(),
        "---\ntitle: Scene One\n---\n\nUnsaved words. First, mine.\n\nSecond.\n"
    );
}

#[test]
fn update_wros_when_already_current_says_so_without_network_advice() {
    let mut desk = Desk::open(book("online-already-current", true), 120, 30);
    let mut sim = online_backend("available", Some("0.1.0~rc3"));
    sim.fetched = None;
    sim.fetch_error = Some("WrOS is already up to date (0.1.0~rc3)".into());
    desk.app.deck.use_test_backend(Box::new(sim));
    desk.app.deck.online_updates = true;
    desk.app.deck.shell.update_flow.online_next = Some(std::time::SystemTime::now());
    desk.app.tick_deck();
    wait_system(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Update WrOS to 0.1.0~rc3");
    wait_system(&mut desk);
    assert!(
        desk.shows("WrOS is up to date"),
        "{}",
        desk.rows().join("\n")
    );
    assert!(!desk.shows("Update WrOS to"));
    assert!(!desk.shows("Check the network"));
}

#[test]
fn online_download_missing_its_baseline_shows_the_version_without_network_advice() {
    let mut desk = Desk::open(book("online-fetch-earlier-update", true), 140, 30);
    let mut sim = online_backend("available", Some("0.1.0~rc18"));
    sim.fetch_error =
        Some("/run/wrappers/bin/pkexec: This update needs WrOS 0.1.0~rc17 first".into());
    desk.app.deck.use_test_backend(Box::new(sim));
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Check for WrOS updates");
    wait_system(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Update WrOS to 0.1.0~rc18");
    wait_system(&mut desk);
    assert!(desk.shows("This update needs WrOS 0.1.0~rc17 first."));
    assert!(!desk.shows("Check the network"));
    assert!(!desk.shows("Update WrOS to"));
}

#[test]
fn date_time_panel_says_whether_the_clock_is_set_from_the_network() {
    let mut desk = Desk::open(book("network-time", true), 100, 30);
    desk.app.deck.simulate();
    system_panel(&mut desk, 4);
    wait_system(&mut desk);
    assert!(desk.shows("    Network time: on · not yet synchronized"));
    assert!(!desk.shows("not available yet"));
    for (ntp, synced, text) in [
        (Some(true), Some(true), "Network time: on · synchronized"),
        (Some(false), Some(false), "Network time: off"),
        (None, None, "Network time: unknown"),
    ] {
        let snapshot = desk.app.deck.snapshot.as_mut().unwrap();
        snapshot.network_time = ntp;
        snapshot.time_synchronized = synced;
        desk.draw();
        assert!(desk.shows(text), "{text}");
    }
}

#[test]
fn a_running_backup_shows_its_step_percentage_and_time_under_cancel() {
    use crate::backup_service::{Job, Progress};
    let mut desk = Desk::open(book("backup-progress", true), 100, 30);
    desk.app.open_settings();
    desk.app.deck.shell.nav.open(Route::Backups);
    desk.app.deck.shell.backup.job = Some(Job::running_for_test(Some(Progress {
        phase: "Encrypting and saving the snapshot".into(),
        percent: Some(0.42),
        offer: None,
    })));
    desk.draw();
    assert!(desk.shows("▸ Cancel current backup operation"));
    assert!(desk.shows("    Working: Encrypting and saving the snapshot · 42% · 0 s"));
    desk.app.deck.shell.backup.job = Some(Job::running_for_test(None));
    desk.draw();
    assert!(desk.shows("    Working: starting · 0 s"));
    desk.app.deck.shell.backup.job = None;
    desk.draw();
    assert!(!desk.shows("Working:"));
    assert!(desk.shows("    No snapshots listed yet; refresh snapshots to check"));
    let status = &mut desk.app.deck.shell.backup.status;
    status.snapshots.push(crate::backup_service::Snapshot {
        id: "a".repeat(64),
        time: "2026-11-01T11:26:50.59245339-08:00".into(),
        _path: "/book".into(),
        project: "Book".into(),
        restore_checked_at: String::new(),
        has_profile: false,
    });
    status.queued_backups.push(Default::default());
    desk.draw();
    assert!(desk.shows("    Newest snapshot: 2026-11-01 11:26 · 1 queued backup waiting"));
}

#[test]
fn power_waits_for_missing_sources_and_failed_document_claims_then_allows_explicit_retry() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, PowerAction, Reply, Request, Simulated};
    struct Recorded(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Recorded {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    for directory in [false, true] {
        let mut desk = Desk::open(book(&format!("power-backing-{directory}"), true), 100, 30);
        let calls = Arc::new(Mutex::new(Vec::new()));
        desk.app
            .deck
            .use_test_backend(Box::new(Recorded(calls.clone(), Simulated::laptop())));
        desk.app.open_system_settings();
        wait_system(&mut desk);
        desk.app.overlay = Overlay::None;
        desk.app.focus = Focus::Editor;
        desk.typed("Retain this original while storage is unavailable. ");
        let original = desk.app.editor.text();
        let position = desk.app.view_position(Pane::Primary).unwrap();
        let path = first_scene(&desk.root);
        let held = path.with_extension("fixture-held");
        fs::rename(&path, &held).unwrap();
        let stored = fs::read(&held).unwrap();
        if directory {
            fs::create_dir(&path).unwrap();
        }
        desk.app.overlay = Overlay::Deck(Page::Power {
            action: PowerAction::Shutdown,
            yes: true,
        });
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::Power(_)))
        );
        assert!(desk.shows("Power unchanged"));
        assert!(desk.app.project.dirty_count() > 0);
        assert!(matches!(
            desk.app.save_state,
            app::SaveState::Failed(_) | app::SaveState::Waiting(_)
        ));
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary).unwrap(), position);
        assert_eq!(fs::read(&held).unwrap(), stored);
        if directory {
            fs::remove_dir(&path).unwrap();
        }
        assert!(!path.exists(), "no unchecked backing source was recreated");
        fs::rename(&held, &path).unwrap();
        desk.key(KeyCode::Enter); // Explicit retry through the retained confirmation.
        wait_system(&mut desk);
        assert!(
            calls
                .lock()
                .unwrap()
                .contains(&Request::Power(PowerAction::Shutdown))
        );
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("Retain this original while storage is unavailable.")
        );
        desk.key(KeyCode::Esc);
        assert_eq!(desk.app.overlay, Overlay::None);
        desk.ctrl('z');
        assert_ne!(
            desk.app.editor.text(),
            original,
            "the retained original still has undo"
        );
    }
}

#[test]
fn native_wifi_enrollment_masks_credentials_handles_cancel_failure_and_success_preserving_both_editors()
 {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, Reply, Request, Simulated};
    struct RecordedWifi(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for RecordedWifi {
        fn simulated(&self) -> bool {
            true
        }
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) = secondary_book(&format!("wifi-enroll-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        desk.typed("Keep both editors during Wi-Fi enrollment. ");
        desk.app
            .with_editor_view(Pane::Primary, |app| app.editor.select((11, 5), (8, 3)));
        desk.app.editor.select((9, 2), (6, 4));
        desk.draw();
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary).unwrap();
        let secondary = desk.app.view_position(Pane::Secondary).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        desk.app
            .deck
            .use_test_backend(Box::new(RecordedWifi(calls.clone(), Simulated::laptop())));

        system_panel(&mut desk, 0);
        wait_system(&mut desk);
        desk.key(KeyCode::Home);
        desk.choose("Scan Wi-Fi networks");
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiNetworks);

        // Select WriterDeck-Cafe (row 2).
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        desk.draw();
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiConnect);
        assert!(desk.shows("WriterDeck-Cafe"));

        // Paste and clipboard-paste secret into masked field; never rendered or leaked to editor.
        desk.app.paste("PRIVATE_WIFI_SECRET_A");
        desk.draw();
        assert!(desk.shows("[hidden]"));
        assert!(!desk.rows().join("\n").contains("PRIVATE_WIFI_SECRET_A"));
        desk.app.clip = "_CLIP_SECRET_B".into();
        desk.ctrl('v');
        desk.draw();
        assert!(!desk.rows().join("\n").contains("_CLIP_SECRET_B"));
        assert_eq!(desk.app.editor.text(), original);

        // Escape cancels and discards the password without calling ConnectWifi.
        desk.key(KeyCode::Esc);
        assert!(desk.app.deck.shell.wifi_form.is_none());
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiNetworks);
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::ConnectWifi { .. }))
        );

        // Reopen WriterDeck-Cafe: test too-short password refusal before worker call.
        desk.key(KeyCode::Enter);
        desk.typed("short");
        desk.key(KeyCode::Enter); // advances selection to Connect
        desk.key(KeyCode::Enter); // submits
        desk.draw();
        assert!(desk.shows("8–63 bytes"));
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiConnect);
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::ConnectWifi { .. }))
        );

        // Select password field, clear it, enter wrong-password, and verify failure recovery.
        desk.key(KeyCode::Home);
        desk.key(KeyCode::Delete);
        desk.typed("wrong-password");
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiConnect);
        assert!(desk.shows("authentication failed"));
        assert!(
            desk.app
                .deck
                .shell
                .wifi_form
                .as_ref()
                .unwrap()
                .password
                .is_empty(),
            "failed attempt clears the secret buffer for retry"
        );
        for req in calls.lock().unwrap().iter() {
            assert!(!format!("{req:?}").contains("wrong-password"));
            assert!(
                !serde_json::to_string(req)
                    .unwrap()
                    .contains("wrong-password")
            );
        }

        // Enter valid password and connect.
        desk.key(KeyCode::Home);
        desk.typed("correct-horse-battery");
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiNetworks);
        assert!(desk.shows("Connected: WriterDeck-Cafe"));
        for req in calls.lock().unwrap().iter() {
            assert!(!format!("{req:?}").contains("correct-horse-battery"));
            assert!(
                !serde_json::to_string(req)
                    .unwrap()
                    .contains("correct-horse-battery")
            );
        }

        // Connect to open network PublicLibrary without a password field.
        desk.key(KeyCode::Home);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiConnect);
        desk.key(KeyCode::Down); // move from default Cancel to Connect
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::WifiNetworks);
        assert!(desk.shows("Connected: PublicLibrary"));

        // Return to Network panel: disconnect and manage saved profiles.
        desk.key(KeyCode::Esc);
        desk.key(KeyCode::Home);
        desk.choose("Disconnect active Wi-Fi");
        wait_system(&mut desk);
        assert!(desk.shows("Wi-Fi disconnected"));

        // Open Saved Wi-Fi profiles.
        desk.key(KeyCode::Home);
        desk.choose("Saved Wi-Fi profiles");
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::SavedWifi);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::SavedWifiProfile);
        desk.key(KeyCode::Enter); // Default is Cancel.
        assert_eq!(desk.app.deck.shell.nav.current(), Route::SavedWifi);

        // Reconnect saved profile by UUID.
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::SavedWifi);
        assert!(calls.lock().unwrap().contains(&Request::ActivateSavedWifi(
            "00000000-0000-4000-8000-000000000001".into()
        )));

        // Forget saved profile by UUID.
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert!(calls.lock().unwrap().contains(&Request::ForgetWifi(
            "00000000-0000-4000-8000-000000000001".into()
        )));

        for _ in 0..4 {
            desk.key(KeyCode::Esc);
        }
        assert_eq!(desk.app.overlay, Overlay::None);
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary).unwrap(), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary).unwrap(), secondary);
        assert_eq!(desk.app.focus, Focus::Secondary);
        desk.ctrl('z');
        assert_ne!(desk.app.editor.text(), original);
    }
}

// ---- offline update review, staging, cancel and repair ---------------------

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use wros_sys::{Backend, Reply, Request, Simulated, UpdateState};

const MEDIA: &str = "/media/usb/wros-signed-updates";

/// A simulated update helper shared with the test, recording every request.
/// The flags make the "helper" lie or fail so the UI's read-back is observable.
#[derive(Clone)]
struct UpdateWorld {
    sim: Arc<Mutex<Simulated>>,
    calls: Arc<Mutex<Vec<Request>>>,
    fail_stage: Arc<AtomicBool>,
    stage_without_firmware: Arc<AtomicBool>,
    cancel_is_noop: Arc<AtomicBool>,
    repair_is_noop: Arc<AtomicBool>,
}
struct WorldBackend(UpdateWorld);
impl Backend for WorldBackend {
    fn simulated(&self) -> bool {
        true
    }
    fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
        let world = &self.0;
        world.calls.lock().unwrap().push(request.clone());
        match &request {
            Request::StageUpdates { .. } if world.fail_stage.load(Ordering::Relaxed) => {
                anyhow::bail!("the helper could not write its journal")
            }
            Request::CancelStagedUpdates if world.cancel_is_noop.load(Ordering::Relaxed) => {
                return Ok(Reply::Message("Cancelled (helper claim).".into()));
            }
            Request::RecoverUpdates if world.repair_is_noop.load(Ordering::Relaxed) => {
                return Ok(Reply::Message("Repaired (helper claim).".into()));
            }
            _ => {}
        }
        let reply = world.sim.lock().unwrap().request(request)?;
        if world.stage_without_firmware.load(Ordering::Relaxed)
            && let Reply::UpdateStaged(staged) = &reply
        {
            let output = serde_json::json!({
                "status": "staged", "transaction_id": staged.transaction_id,
                "review_id": staged.review_id, "packages": staged.packages,
                "restart_required": true, "firmware_missing": ["ath9k_htc"],
            });
            return Ok(Reply::UpdateStaged(wros_sys::system_views::update_staged(
                &output.to_string(),
                &staged.review_id,
            )?));
        }
        if world.stage_without_firmware.load(Ordering::Relaxed)
            && let Reply::Recovery(recovery) = &reply
            && recovery.staged_update
        {
            let mut output = serde_json::to_value(recovery)?;
            output["firmware_missing"] = serde_json::json!(["ath9k_htc"]);
            return Ok(Reply::Recovery(wros_sys::system_views::recovery_status(
                &output.to_string(),
            )?));
        }
        Ok(reply)
    }
}
impl UpdateWorld {
    fn install(desk: &mut Desk) -> Self {
        let world = Self {
            sim: Arc::new(Mutex::new(Simulated::laptop())),
            calls: Arc::default(),
            fail_stage: Arc::default(),
            stage_without_firmware: Arc::default(),
            cancel_is_noop: Arc::default(),
            repair_is_noop: Arc::default(),
        };
        desk.app
            .deck
            .use_test_backend(Box::new(WorldBackend(world.clone())));
        world
    }
    fn calls(&self) -> Vec<Request> {
        self.calls.lock().unwrap().clone()
    }
    fn count(&self, wanted: impl Fn(&Request) -> bool) -> usize {
        self.calls().iter().filter(|r| wanted(r)).count()
    }
    /// Requests that change the system: none may precede an explicit confirmation.
    fn mutations(&self) -> usize {
        self.count(|r| {
            matches!(
                r,
                Request::StageUpdates { .. }
                    | Request::CancelStagedUpdates
                    | Request::RecoverUpdates
                    | Request::GoBackToPreviousVersion
                    | Request::Power(_)
            )
        })
    }
    fn stages(&self) -> Vec<(String, String)> {
        self.calls()
            .into_iter()
            .filter_map(|r| match r {
                Request::StageUpdates {
                    bundle_dir,
                    review_id,
                } => Some((bundle_dir, review_id)),
                _ => None,
            })
            .collect()
    }
    fn state(&self) -> UpdateState {
        self.sim.lock().unwrap().recovery.update_state
    }
}

fn wait_backup(desk: &mut Desk) {
    let backup = &mut desk.app.deck.shell.backup;
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while let Some(job) = &backup.job {
        assert!(
            std::time::Instant::now() < end,
            "backup helper did not finish: {} · {}",
            backup.notice,
            job.status_line()
        );
        backup.tick();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    desk.draw();
}

/// Replace the backup service's answer with a known one, as if just read.
fn set_backup(desk: &mut Desk, configured: bool, fresh: bool) {
    let root = desk.app.project.root.to_string_lossy().into_owned();
    let backup = &mut desk.app.deck.shell.backup;
    backup.status.configured = configured;
    backup.status_ok = true;
    backup.status.snapshots = if fresh {
        vec![crate::backup_service::Snapshot {
            id: "a".repeat(64),
            time: chrono::Utc::now().to_rfc3339(),
            _path: root,
            project: "Book".into(),
            restore_checked_at: String::new(),
            has_profile: false,
        }]
    } else {
        vec![]
    };
    desk.draw();
}

fn review_by_path(desk: &mut Desk, path: &str) {
    desk.choose("Review a signed update bundle by path");
    assert_eq!(desk.app.deck.shell.nav.current(), Route::UpdateBundleForm);
    desk.app.paste(path);
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    wait_system(desk);
}

fn reach_confirm(desk: &mut Desk) {
    review_by_path(desk, MEDIA);
    assert_eq!(desk.app.deck.shell.nav.current(), Route::UpdateReview);
    desk.choose("Continue to confirmation");
    assert_eq!(desk.app.deck.shell.nav.current(), Route::UpdateConfirm);
    wait_backup(desk);
}

fn route(desk: &Desk) -> Route {
    desk.app.deck.shell.nav.current()
}

/// Escape out of Settings entirely, whatever screen it is on.
fn close_all(desk: &mut Desk) {
    for _ in 0..10 {
        if desk.app.overlay == Overlay::None {
            return;
        }
        desk.key(KeyCode::Esc);
    }
    assert_eq!(desk.app.overlay, Overlay::None);
}

const SIZES: [(u16, u16); 4] = [(80, 24), (100, 30), (120, 40), (160, 50)];

#[test]
fn update_review_lists_signer_expiry_and_exact_changes_and_installs_nothing_at_four_sizes() {
    for (width, height) in SIZES {
        let (mut desk, note) =
            secondary_book(&format!("update-review-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        let world = UpdateWorld::install(&mut desk);
        desk.typed("Primary update draft. ");
        desk.typed("Secondary update notes. ");
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary).unwrap();
        let secondary = desk.app.view_position(Pane::Secondary).unwrap();
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        // Opening the panel only reads status.
        assert!(world.calls().iter().all(|r| *r == Request::RecoveryStatus));
        assert!(desk.shows("Update state: idle"));
        assert!(!desk.shows("unavailable pending"));

        // Find media mounts and then reviews; the review lists every change.
        desk.choose("Find update media");
        wait_system(&mut desk);
        assert_eq!(
            route(&desk),
            Route::UpdateReview,
            "{}",
            desk.rows().join("\n")
        );
        let calls = world.calls();
        assert!(calls.contains(&Request::FindUpdateMedia));
        assert!(calls.contains(&Request::ReviewUpdateBundle {
            bundle_dir: "/run/wros-update/media/0".into()
        }));
        assert!(desk.shows("SIMULATED"));
        assert!(desk.shows("Signed by key SIMULATED-NO-KEY-CHECKED"));
        assert!(desk.shows("Valid until 2026-12-31"));
        assert!(desk.shows("Upgrade wros: 0.1.0~rc1 → 0.1.0~rc2"));
        assert!(desk.shows("Install wros-help: not installed → 0.1.0~rc2"));
        assert!(desk.shows("2 package changes"));
        assert!(desk.shows("A fresh backup is recommended first."));
        // The safe row is the default and nothing has been staged.
        assert!(desk.shows("▸ Back · do not install anything"));
        assert_eq!(world.mutations(), 0);
        assert_eq!(world.state(), UpdateState::Idle);

        // Backing out drops the review: it must be authenticated again.
        desk.key(KeyCode::Esc);
        assert_eq!(
            route(&desk),
            Route::Panel(crate::app::shell::Panel::Updates)
        );
        assert!(desk.app.deck.shell.update_flow.review.is_none());
        assert_eq!(world.mutations(), 0);

        for _ in 0..3 {
            desk.key(KeyCode::Esc);
        }
        assert_eq!(desk.app.overlay, Overlay::None);
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary).unwrap(), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary).unwrap(), secondary);
        assert_eq!(desk.app.focus, Focus::Secondary);
    }
}

#[test]
fn update_path_entry_refuses_reserved_locations_without_sending_anything() {
    for (width, height) in SIZES {
        let mut desk = Desk::open(book(&format!("update-paths-{width}"), true), width, height);
        let world = UpdateWorld::install(&mut desk);
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        let before = world.calls().len();
        desk.choose("Review a signed update bundle by path");
        assert!(desk.shows("Create an encrypted backup first to keep your projects safe."));
        for (path, why) in [
            ("relative/bundle", "absolute directory path"),
            ("/etc", "update media"),
            ("/var/lib/wros-update/public", "update media"),
            ("/run/wros-update", "update media"),
            ("/home/writer/novel", "update media"),
            ("/media/../etc", "absolute directory path"),
        ] {
            desk.key(KeyCode::Home);
            desk.key(KeyCode::Delete);
            desk.app.paste(path);
            desk.key(KeyCode::Enter);
            desk.key(KeyCode::Enter);
            assert!(!desk.app.deck.busy, "{path} was sent");
            assert!(
                desk.app.deck.note.contains(why),
                "{path}: {}",
                desk.app.deck.note
            );
            assert_eq!(route(&desk), Route::UpdateBundleForm);
        }
        assert_eq!(
            world.calls().len(),
            before,
            "refused paths reached the worker"
        );
    }
}

#[test]
fn update_confirmation_defaults_to_cancel_and_stages_only_after_every_gate_passes() {
    for (width, height) in SIZES {
        let (mut desk, note) =
            secondary_book(&format!("update-confirm-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        let world = UpdateWorld::install(&mut desk);
        desk.typed("Draft before the update. ");
        let original = desk.app.editor.text();
        system_panel(&mut desk, 5);
        wait_system(&mut desk);

        // Default is Cancel: Enter on the untouched confirmation does nothing.
        reach_confirm(&mut desk);
        assert!(
            desk.shows("▸ Cancel · do not install this update"),
            "{}",
            desk.rows().join("\n")
        );
        assert!(desk.shows("Stage this update"));
        desk.key(KeyCode::Enter);
        assert_eq!(
            route(&desk),
            Route::Panel(crate::app::shell::Panel::Updates)
        );
        assert_eq!(world.mutations(), 0);

        // Backup recommended and configured, but none is fresh: refused.
        reach_confirm(&mut desk);
        set_backup(&mut desk, true, false);
        assert!(desk.shows("Backup: none in the last 24 hours"));
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert_eq!(route(&desk), Route::UpdateConfirm);
        assert_eq!(world.mutations(), 0, "staged without a fresh backup");
        assert!(desk.app.deck.note.contains("no backup of this project"));

        // A backup status that was never read is also refused (fail closed).
        desk.app.deck.shell.backup.status_ok = false;
        desk.key(KeyCode::Enter);
        assert_eq!(world.mutations(), 0, "staged on unknown backup status");
        wait_backup(&mut desk);

        // Unsaved edits with a conflicting external change are refused.
        set_backup(&mut desk, true, true);
        assert!(desk.shows("Backup: fresh"));
        close_all(&mut desk);
        desk.typed("Unsaved edit before external conflict. ");
        fs::write(&note, "External file modification.\n").unwrap();
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        reach_confirm(&mut desk);
        set_backup(&mut desk, true, true);
        desk.app.deck.note.clear();
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert_eq!(
            world.mutations(),
            0,
            "staged over unsaved or conflicting work"
        );
        assert!(
            desk.app
                .deck
                .note
                .contains("unsaved buffers or source conflicts"),
            "{}",
            desk.app.deck.note
        );
        assert_eq!(route(&desk), Route::UpdateConfirm);
        assert_ne!(desk.app.editor.text(), original);
    }

    // A clean tree with a fresh backup stages exactly what was reviewed.
    for (width, height) in SIZES {
        let (mut desk, note) =
            secondary_book(&format!("update-stage-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        let world = UpdateWorld::install(&mut desk);
        desk.typed("Primary draft kept through staging. ");
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary).unwrap();
        let secondary = desk.app.view_position(Pane::Secondary).unwrap();
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        reach_confirm(&mut desk);
        let reviewed = desk
            .app
            .deck
            .shell
            .update_flow
            .review
            .clone()
            .unwrap()
            .review_id;
        set_backup(&mut desk, true, true);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(world.stages(), [(MEDIA.to_string(), reviewed.clone())]);
        assert_eq!(world.state(), UpdateState::Staged);
        // The staged screen reflects what the system read back, not the reply.
        assert_eq!(
            route(&desk),
            Route::UpdateStaged,
            "{}",
            desk.rows().join("\n")
        );
        assert!(desk.shows("System reports: update staged"));
        assert!(desk.shows("Staged packages: wros, wros-help"));
        assert!(desk.shows("▸ Not now · leave the update staged"));
        assert!(
            world.count(|r| *r == Request::RecoveryStatus) >= 2,
            "status was not re-read after staging"
        );
        // Nothing restarted and the writing context is untouched.
        assert_eq!(world.count(|r| matches!(r, Request::Power(_))), 0);
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary).unwrap(), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary).unwrap(), secondary);
        assert!(desk.app.deck.shell.update_flow.review.is_none());
    }
}

/// Stand in for the backup helper: the next backup answers with `result`.
fn backup_answers(desk: &mut Desk, result: Result<bool, &str>) {
    let root = desk.app.project.root.to_string_lossy().into_owned();
    let mut status = crate::backup_service::Status {
        configured: true,
        ..Default::default()
    };
    let result = result.map(|fresh| {
        if fresh {
            status.snapshots = vec![crate::backup_service::Snapshot {
                id: "b".repeat(64),
                time: chrono::Utc::now().to_rfc3339(),
                _path: root,
                project: "Book".into(),
                restore_checked_at: String::new(),
                has_profile: false,
            }];
        }
        status
    });
    let result = result.map_err(str::to_string);
    desk.app.deck.shell.backup.job =
        Some(crate::backup_service::spawn_work("test-backup", move |_, _| result).unwrap());
}

/// Tick the app until the back-up-then-stage chain has nothing left to do.
fn wait_chain(desk: &mut Desk) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while (desk.app.deck.shell.update_flow.chain.is_some() || desk.app.deck.busy)
        && std::time::Instant::now() < end
    {
        desk.app.tick_deck();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(
        desk.app.deck.shell.update_flow.chain.is_none(),
        "{:?}: {}",
        desk.app.deck.shell.update_flow.chain,
        desk.app.deck.note
    );
    desk.draw();
}

#[test]
fn back_up_then_stage_stages_only_after_a_verified_backup_and_restarts_only_when_confirmed() {
    // A backup that fails stages nothing and says which step stopped.
    let mut desk = Desk::open(book("update-chain-fail", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, false);
    assert!(
        desk.shows("Back up, then stage"),
        "{}",
        desk.rows().join("\n")
    );
    assert!(desk.shows("Back up, stage and restart"));
    desk.choose("Back up, then stage");
    assert!(desk.app.deck.shell.update_flow.chain.is_some());
    backup_answers(&mut desk, Err("Google Drive could not be reached"));
    wait_chain(&mut desk);
    assert_eq!(world.mutations(), 0, "staged without a verified backup");
    assert!(
        desk.app
            .deck
            .note
            .contains("The backup did not finish, so nothing was staged"),
        "{}",
        desk.app.deck.note
    );
    assert!(
        desk.app
            .deck
            .note
            .contains("Google Drive could not be reached")
    );

    // A verified backup stages exactly the reviewed update, and nothing restarts.
    let reviewed = desk
        .app
        .deck
        .shell
        .update_flow
        .review
        .clone()
        .unwrap()
        .review_id;
    desk.choose("Back up, then stage");
    backup_answers(&mut desk, Ok(true));
    wait_chain(&mut desk);
    assert_eq!(world.stages(), [(MEDIA.to_string(), reviewed)]);
    assert_eq!(route(&desk), Route::UpdateStaged);
    assert_eq!(world.count(|r| matches!(r, Request::Power(_))), 0);

    // The restart variant restarts once the system reports the update staged.
    let mut desk = Desk::open(book("update-chain-restart", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    desk.typed("Words saved before the restart. ");
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, false);
    desk.choose("Back up, stage and restart");
    backup_answers(&mut desk, Ok(true));
    wait_chain(&mut desk);
    assert_eq!(world.stages().len(), 1);
    assert_eq!(world.state(), UpdateState::Staged);
    assert_eq!(
        world.count(|r| *r == Request::Power(wros_sys::PowerAction::Restart)),
        1,
        "{}",
        desk.app.deck.note
    );
    assert_eq!(desk.app.project.dirty_count(), 0, "words were saved first");

    // A backup that finished but left no fresh snapshot is not trusted either.
    let mut desk = Desk::open(book("update-chain-stale", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, false);
    desk.choose("Back up, stage and restart");
    backup_answers(&mut desk, Ok(false));
    wait_chain(&mut desk);
    assert_eq!(world.mutations(), 0);
}

#[test]
fn back_up_stage_and_restart_carries_on_while_the_writer_looks_elsewhere() {
    // Seen on the laptop: the writer left the update screens to watch the backup in
    // Settings › Backups, and nothing was staged or restarted when it finished.
    let mut desk = Desk::open(book("update-chain-away", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, false);
    desk.choose("Back up, stage and restart");
    // While it backs up, the message says how far the backup got.
    desk.app.deck.shell.backup.job = Some(crate::backup_service::Job::running_for_test(Some(
        crate::backup_service::Progress {
            phase: "Checking the backup restores".into(),
            percent: Some(0.42),
            offer: None,
        },
    )));
    desk.app.tick_deck();
    desk.draw();
    assert!(
        desk.app
            .deck
            .note
            .contains("Checking the backup restores · 42%")
            && desk.app.deck.note.contains("WrOS restarts"),
        "{}",
        desk.app.deck.note
    );
    assert!(
        desk.shows("Checking the backup restores · 42%"),
        "{}",
        desk.rows().join("\n")
    );
    for _ in 0..4 {
        desk.key(KeyCode::Esc);
    }
    backup_answers(&mut desk, Ok(true));
    wait_chain(&mut desk);
    assert_eq!(world.stages().len(), 1, "{}", desk.app.deck.note);
    assert_eq!(
        world.count(|r| *r == Request::Power(wros_sys::PowerAction::Restart)),
        1,
        "{}",
        desk.app.deck.note
    );

    // Cancel on the confirmation screen ends the chain: the backup may finish, nothing is staged.
    let mut desk = Desk::open(book("update-chain-cancel", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, false);
    desk.choose("Back up, stage and restart");
    for _ in 0..5 {
        desk.key(KeyCode::Up);
    }
    desk.choose("Cancel · do not install this update");
    backup_answers(&mut desk, Ok(true));
    wait_chain(&mut desk);
    assert_eq!(world.mutations(), 0, "{}", desk.app.deck.note);
    assert_eq!(world.count(|r| matches!(r, Request::Power(_))), 0);
}

#[test]
fn firmware_waits_until_backup_then_stage_finishes() {
    let mut desk = Desk::open(book("firmware-waits-for-update", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, false);
    desk.choose("Back up, then stage");
    desk.app.deck.shell.backup.job = Some(crate::backup_service::Job::running_for_test(None));
    close_all(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Firmware for a new device");
    assert!(!desk.app.deck.busy);
    assert!(desk.shows("Firmware can be added after the update backup and staging finish."));
    assert_eq!(world.count(|r| *r == Request::AddDeviceFirmware), 0);
    backup_answers(&mut desk, Ok(true));
    wait_chain(&mut desk);
    assert_eq!(world.stages().len(), 1);
}

#[test]
#[cfg(unix)]
fn power_restarts_only_the_writing_app_once_nothing_is_running() {
    let mut desk = Desk::open(book("restart-app", true), 80, 24);
    system_panel(&mut desk, 2);
    assert!(
        desk.shows("Restart the writing app · you stay signed in"),
        "{}",
        desk.rows().join(
            "
"
        )
    );
    desk.app.deck.busy = true;
    desk.choose("Restart the writing app");
    assert!(!desk.app.deck.app_restart_requested);
    assert!(
        desk.app.deck.note.contains("still running"),
        "{}",
        desk.app.deck.note
    );
    desk.app.deck.busy = false;
    desk.key(KeyCode::Enter);
    assert!(desk.app.deck.app_restart_requested);
    assert!(desk.app.deck.note.contains("restarting the writing app"));
}

#[test]
fn an_app_only_update_installs_now_and_restarts_only_the_writing_app() {
    use wros_sys::PowerAction;
    let mut desk = Desk::open(book("update-live", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    world.sim.lock().unwrap().staged_live = true;
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, true);
    desk.choose("Stage this update");
    wait_system(&mut desk);
    assert_eq!(route(&desk), Route::UpdateStaged);
    assert!(
        desk.shows("Install now · only the writing app restarts"),
        "{}",
        desk.rows().join("\n")
    );
    desk.choose("Install now");
    wait_system(&mut desk);
    assert_eq!(world.count(|r| *r == Request::ApplyStagedUpdate), 1);
    assert_eq!(world.count(|r| matches!(r, Request::Power(_))), 0);
    assert!(
        desk.app.deck.app_restart_requested,
        "{}",
        desk.app.deck.note
    );
    assert!(
        desk.app.deck.note.contains("restarting the writing app"),
        "{}",
        desk.app.deck.note
    );

    // An update that needs a restart never offers to install now.
    let mut desk = Desk::open(book("update-not-live", true), 100, 30);
    let _world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, true);
    desk.choose("Stage this update");
    wait_system(&mut desk);
    assert_eq!(route(&desk), Route::UpdateStaged);
    assert!(
        !desk.shows("Install now"),
        "{}
{:?}",
        desk.rows().join(
            "
"
        ),
        desk.app.deck.shell.update_flow.staged
    );
    assert!(!desk.app.deck.app_restart_requested);

    // One press with restart: an app-only update installs now instead of rebooting.
    let mut desk = Desk::open(book("update-live-chain", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    world.sim.lock().unwrap().staged_live = true;
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, false);
    desk.choose("Back up, stage and restart");
    backup_answers(&mut desk, Ok(true));
    wait_chain(&mut desk);
    assert_eq!(world.count(|r| *r == Request::ApplyStagedUpdate), 1);
    assert_eq!(
        world.count(|r| *r == Request::Power(PowerAction::Restart)),
        0
    );
    assert!(
        desk.app.deck.app_restart_requested,
        "{}",
        desk.app.deck.note
    );
}

#[test]
fn update_backup_not_set_up_does_not_block_but_is_shown_and_no_backup_is_never_called_fresh() {
    let mut desk = Desk::open(book("update-no-backup", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, false, false);
    assert!(desk.shows("Backup: none is set up. An encrypted backup keeps your projects safe."));
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    assert_eq!(world.stages().len(), 1);
    assert_eq!(route(&desk), Route::UpdateStaged);
}

#[test]
fn a_changed_bundle_returns_to_review_with_an_explanation_and_stages_only_the_new_id() {
    for (width, height) in SIZES {
        let mut desk = Desk::open(
            book(&format!("update-changed-{width}"), true),
            width,
            height,
        );
        let world = UpdateWorld::install(&mut desk);
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        reach_confirm(&mut desk);
        set_backup(&mut desk, true, true);
        let old = desk.app.deck.shell.update_flow.review.clone().unwrap();
        // The media is swapped after the writer reviewed it.
        world.sim.lock().unwrap().bundle_revision += 1;
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(world.state(), UpdateState::Idle, "nothing may be staged");
        assert_eq!(
            route(&desk),
            Route::UpdateReview,
            "{}",
            desk.rows().join("\n")
        );
        assert!(desk.shows("Changed since your last review"));
        let shown = desk.app.deck.shell.update_flow.review.clone().unwrap();
        assert_ne!(shown.review_id, old.review_id);
        assert_eq!(shown.review_id, world.sim.lock().unwrap().review_id());
        assert!(desk.shows("▸ Back · do not install anything"));
        // Exactly one stage attempt, with the id the writer had approved.
        assert_eq!(world.stages(), [(MEDIA.to_string(), old.review_id.clone())]);

        // The writer approves the new list explicitly; only then is it staged.
        desk.choose("Continue to confirmation");
        wait_backup(&mut desk);
        set_backup(&mut desk, true, true);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(world.stages().len(), 2);
        assert_eq!(world.stages()[1].1, shown.review_id);
        assert_eq!(world.state(), UpdateState::Staged);
        assert_eq!(route(&desk), Route::UpdateStaged);
    }
}

#[test]
fn a_failed_stage_of_an_unchanged_update_says_so_and_stays_on_the_confirmation() {
    let mut desk = Desk::open(book("update-stage-fails", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, true);
    world.fail_stage.store(true, Ordering::Relaxed);
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    assert_eq!(world.state(), UpdateState::Idle);
    assert_eq!(route(&desk), Route::UpdateConfirm);
    let result = desk.app.deck.shell.update_flow.last_result.clone().unwrap();
    assert!(
        result.contains("the helper could not write its journal"),
        "{result}"
    );
    assert!(result.contains("unchanged"), "{result}");
    assert!(result.contains("nothing was installed"), "{result}");
    assert!(desk.app.deck.shell.update_flow.recheck.is_none());
    // The Cancel row is still the way out, and retrying works once the helper does.
    world.fail_stage.store(false, Ordering::Relaxed);
    set_backup(&mut desk, true, true);
    desk.key(KeyCode::Enter);
    wait_system(&mut desk);
    assert_eq!(world.state(), UpdateState::Staged);
}

#[test]
fn staging_with_missing_firmware_shows_the_warning_before_restart() {
    let mut desk = Desk::open(book("stage-missing-firmware", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    world.stage_without_firmware.store(true, Ordering::Relaxed);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, false);
    desk.choose("Back up, stage and restart");
    backup_answers(&mut desk, Ok(true));
    wait_chain(&mut desk);
    assert_eq!(route(&desk), Route::UpdateStaged);
    assert!(
        desk.shows("Missing firmware: ath9k_htc"),
        "{}",
        desk.rows().join("\n")
    );
    assert!(desk.shows("Restart now to install the staged update"));
    assert_eq!(world.count(|r| matches!(r, Request::Power(_))), 0);

    // A fresh writing session only gets the public recovery state.
    desk.app.deck.shell.update_flow.staged = None;
    assert!(desk.shows("Missing firmware: ath9k_htc"));
}

#[test]
fn staged_update_restart_needs_saved_work_and_cancel_rereads_what_the_system_says() {
    for (width, height) in SIZES {
        let (mut desk, note) =
            secondary_book(&format!("update-staged-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        let world = UpdateWorld::install(&mut desk);
        desk.typed("Words that must survive the restart request. ");
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        reach_confirm(&mut desk);
        set_backup(&mut desk, true, true);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(route(&desk), Route::UpdateStaged);

        // "Not now" is the default and sends nothing; the staged update stays.
        desk.key(KeyCode::Enter);
        assert_eq!(
            route(&desk),
            Route::Panel(crate::app::shell::Panel::Updates)
        );
        assert_eq!(world.state(), UpdateState::Staged);
        assert_eq!(world.mutations(), 1, "only the stage itself");
        assert!(desk.shows("An update is staged"));

        // Restart is refused while work is unsaved or conflicting.
        close_all(&mut desk);
        desk.typed("Unsaved edit. ");
        fs::write(&note, "External change while an update is staged.\n").unwrap();
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        desk.choose("An update is staged");
        assert_eq!(route(&desk), Route::UpdateStaged);
        desk.app.deck.note.clear();
        desk.choose("Restart now to install the staged update");
        assert_eq!(world.count(|r| matches!(r, Request::Power(_))), 0);
        assert!(
            desk.app
                .deck
                .note
                .contains("unsaved buffers or source conflicts"),
            "{}",
            desk.app.deck.note
        );
    }

    for (width, height) in SIZES {
        let (mut desk, note) =
            secondary_book(&format!("update-restart-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        let world = UpdateWorld::install(&mut desk);
        desk.typed("Saved words before restart. ");
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        reach_confirm(&mut desk);
        set_backup(&mut desk, true, true);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(route(&desk), Route::UpdateStaged);
        desk.choose("Restart now to install the staged update");
        wait_system(&mut desk);
        assert_eq!(
            world.count(|r| *r == Request::Power(wros_sys::PowerAction::Restart)),
            1
        );
        assert_eq!(desk.app.project.dirty_count(), 0, "work was saved first");

        // A restart is only offered while the system confirms a staged update.
        world.sim.lock().unwrap().recovery.update_state = UpdateState::Idle;
        desk.app.refresh_recovery();
        wait_system(&mut desk);
        desk.choose("Restart now to install the staged update");
        assert_eq!(
            world.count(|r| matches!(r, Request::Power(_))),
            1,
            "restart requested without a confirmed staged update"
        );
    }
}

#[test]
fn cancelling_a_staged_update_is_never_assumed_and_follows_the_readback() {
    for (width, height) in SIZES {
        let mut desk = Desk::open(book(&format!("update-cancel-{width}"), true), width, height);
        let world = UpdateWorld::install(&mut desk);
        system_panel(&mut desk, 5);
        wait_system(&mut desk);
        reach_confirm(&mut desk);
        set_backup(&mut desk, true, true);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(route(&desk), Route::UpdateStaged);

        // The helper claims success but nothing changed: the screens must say so.
        world.cancel_is_noop.store(true, Ordering::Relaxed);
        desk.choose("Cancel staged update");
        wait_system(&mut desk);
        assert_eq!(
            desk.app
                .deck
                .shell
                .recovery
                .as_ref()
                .map(|r| r.update_state),
            Some(UpdateState::Staged),
            "cancel optimistically cleared the cached status"
        );
        assert_eq!(
            route(&desk),
            Route::Panel(crate::app::shell::Panel::Updates)
        );
        assert!(desk.shows("An update is staged"));
        assert!(desk.shows("Update state: staged"));

        // A real cancel returns the system to idle and the screens follow.
        world.cancel_is_noop.store(false, Ordering::Relaxed);
        desk.choose("An update is staged");
        desk.choose("Cancel staged update");
        wait_system(&mut desk);
        assert_eq!(world.state(), UpdateState::Idle);
        assert_eq!(
            desk.app
                .deck
                .shell
                .recovery
                .as_ref()
                .map(|r| r.update_state),
            Some(UpdateState::Idle)
        );
        assert!(!desk.shows("An update is staged"));
        assert!(desk.shows("Last update result: SIMULATED: staged update cancelled"));
        assert!(desk.app.deck.shell.update_flow.staged.is_none());
    }
}

#[test]
fn recovery_shows_update_state_and_repair_sits_behind_a_default_cancel_confirmation() {
    for (width, height) in SIZES {
        let (mut desk, note) =
            secondary_book(&format!("update-repair-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        let world = UpdateWorld::install(&mut desk);
        {
            let mut sim = world.sim.lock().unwrap();
            sim.recovery.interrupted_dpkg = true;
            sim.recovery.unconfigured_packages = vec!["grimoire".into()];
            sim.recovery.update_state = UpdateState::Interrupted;
        }
        desk.typed("Writing kept through repair. ");
        let original = desk.app.editor.text();
        system_panel(&mut desk, 6);
        wait_system(&mut desk);
        assert!(desk.shows("Each update keeps the previous WrOS version in the start menu."));
        assert!(desk.shows("Create an encrypted backup to keep your projects safe."));
        desk.choose("Recovery status, repair and staged update");
        wait_system(&mut desk);
        assert_eq!(route(&desk), Route::RecoveryView);
        assert!(desk.shows("Update state: interrupted"));
        assert!(desk.shows("Interrupted dpkg packages: grimoire"));
        assert!(desk.shows("ext4"));
        assert!(!desk.shows("not qualified"));

        // Repair: confirmation first, Cancel by default, nothing sent on Enter.
        desk.choose("Repair interrupted update or packages");
        assert_eq!(route(&desk), Route::RepairConfirm);
        assert!(desk.shows("▸ Cancel · do not repair"));
        desk.key(KeyCode::Enter);
        assert_eq!(route(&desk), Route::RecoveryView);
        assert_eq!(world.mutations(), 0);

        // A repair the helper only claims is shown as still needed.
        world.repair_is_noop.store(true, Ordering::Relaxed);
        desk.choose("Repair interrupted update or packages");
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(world.count(|r| *r == Request::RecoverUpdates), 1);
        assert_eq!(route(&desk), Route::RecoveryView);
        assert!(
            desk.shows("Interrupted dpkg packages: grimoire"),
            "repair optimistically cleared the cached status:\n{}",
            desk.rows().join("\n")
        );

        // A real repair is followed by a fresh read of the system.
        world.repair_is_noop.store(false, Ordering::Relaxed);
        desk.choose("Repair interrupted update or packages");
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(world.count(|r| *r == Request::RecoverUpdates), 2);
        assert!(!desk.shows("Interrupted dpkg packages"));
        assert!(desk.shows("Update state: recovered"));
        assert!(desk.shows("Last result: SIMULATED: repair finished"));
        for _ in 0..4 {
            desk.key(KeyCode::Esc);
        }
        assert_eq!(desk.app.overlay, Overlay::None);
        assert_eq!(desk.app.editor.text(), original);
    }
}

#[test]
fn recovery_during_apply_offers_no_cancel_or_repair() {
    let mut desk = Desk::open(book("update-applying", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    world.sim.lock().unwrap().recovery.update_state = UpdateState::Applying;
    system_panel(&mut desk, 6);
    wait_system(&mut desk);
    desk.choose("Recovery status, repair and staged update");
    wait_system(&mut desk);
    assert!(desk.shows("Update state: applying"));
    assert!(desk.shows("cannot be cancelled"));
    assert!(!desk.shows("Cancel staged update"));
    assert!(!desk.shows("Repair"));
    // Even walking every row sends no mutating request.
    for _ in 0..12 {
        desk.key(KeyCode::Down);
    }
    assert_eq!(world.mutations(), 0);
}

#[test]
fn google_token_file_form_fills_in_the_mounted_stick_and_never_reviews_it_as_an_update() {
    use crate::app::backup::FormKind;
    let mut desk = Desk::open(book("google-token-file", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    desk.app.open_settings();
    desk.app.deck.shell.nav.open(Route::Backups);
    desk.app
        .open_backup_form(FormKind::GoogleFile, String::new());
    wait_system(&mut desk);
    let rows = desk.app.deck.shell.backup.form.as_ref().unwrap().rows();
    assert_eq!(
        rows[0],
        "Authorization file (absolute path): /run/wros-update/media/0/wros-drive-token.json"
    );
    assert!(
        desk.app
            .deck
            .shell
            .backup
            .notice
            .starts_with("Stick mounted read-only at /run/wros-update/media/0.")
    );
    assert_eq!(route(&desk), Route::BackupForm);
    assert!(world.calls().contains(&Request::FindUpdateMedia));
    assert_eq!(
        world.count(|r| matches!(r, Request::ReviewUpdateBundle { .. })),
        0
    );

    // Without a stick the path stays empty for typing, and Escape still discards the form.
    desk.key(KeyCode::Esc);
    world.sim.lock().unwrap().media = None;
    desk.app
        .open_backup_form(FormKind::GoogleFile, String::new());
    wait_system(&mut desk);
    assert!(
        desk.app
            .deck
            .shell
            .backup
            .notice
            .starts_with("No stick labelled WROS-UPDATE")
    );
    desk.app.paste("/home/writer/token.json");
    let rows = desk.app.deck.shell.backup.form.as_ref().unwrap().rows();
    assert_eq!(
        rows[0],
        "Authorization file (absolute path): /home/writer/token.json"
    );
    desk.key(KeyCode::Esc);
    assert!(desk.app.deck.shell.backup.form.is_none());
    assert_eq!(route(&desk), Route::Backups);
}

#[test]
fn update_failures_say_what_the_writer_can_do_next() {
    let mut desk = Desk::open(book("update-errors", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);

    // No media inserted.
    world.sim.lock().unwrap().media = None;
    desk.choose("Find update media");
    wait_system(&mut desk);
    assert_eq!(
        route(&desk),
        Route::Panel(crate::app::shell::Panel::Updates)
    );
    assert!(desk.app.deck.note.contains("No update media found"));
    assert!(desk.app.deck.note.contains("WROS-UPDATE"));
    assert!(desk.shows("Last update result: No update media found"));

    // A bundle the helper cannot authenticate.
    struct Failing(Arc<Mutex<Vec<Request>>>);
    impl Backend for Failing {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            match request {
                Request::ReviewUpdateBundle { .. } => {
                    anyhow::bail!("the signature does not match a pinned WrOS key")
                }
                Request::FindUpdateMedia => anyhow::bail!("pkexec: Not authorized"),
                other => Simulated::laptop().request(other),
            }
        }
    }
    let seen = Arc::new(Mutex::new(Vec::new()));
    desk.app
        .deck
        .use_test_backend(Box::new(Failing(seen.clone())));
    review_by_path(&mut desk, MEDIA);
    assert_eq!(
        route(&desk),
        Route::UpdateBundleForm,
        "stays to correct the path"
    );
    let note = desk.app.deck.note.clone();
    assert!(note.contains("Update not reviewed"), "{note}");
    assert!(note.contains("signature does not match"), "{note}");
    assert!(note.contains("Nothing was changed"), "{note}");
    assert!(note.contains("try again"), "{note}");
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Home);
    desk.choose("Find update media");
    wait_system(&mut desk);
    let note = desk.app.deck.note.clone();
    assert!(note.contains("Not authorized"), "{note}");
    assert!(note.contains("Nothing was mounted"), "{note}");
    assert!(note.contains("enter a folder path"), "{note}");
    assert!(
        seen.lock()
            .unwrap()
            .iter()
            .all(|r| !matches!(r, Request::StageUpdates { .. } | Request::Power(_)))
    );
}

#[test]
fn updates_and_recovery_without_a_service_do_not_claim_anything() {
    let mut desk = Desk::open(book("update-no-service", true), 80, 24);
    // No backend at all (as in a test session): opening the panels is harmless.
    system_panel(&mut desk, 5);
    assert!(!desk.app.deck.busy);
    assert!(desk.app.deck.shell.recovery.is_none());
    assert!(!desk.shows("An update is staged"));
    desk.choose("Review a signed update bundle by path");
    desk.app.paste(MEDIA);
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    assert!(!desk.app.deck.busy);
    assert_eq!(route(&desk), Route::UpdateBundleForm);
    assert!(desk.app.deck.shell.update_flow.review.is_none());
}

#[test]
fn live_installer_handoff_confirmation_and_dirty_buffer_gate_preserve_both_editors_at_four_sizes() {
    use wros_sys::Simulated;
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) =
            secondary_book(&format!("live-installer-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        desk.app
            .deck
            .use_test_backend(Box::new(Simulated::laptop()));
        desk.typed("Live session draft before starting encrypted installer. ");
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary);
        let secondary = desk.app.view_position(Pane::Secondary);

        // Installed session (live_session == false) refuses live installer handoff.
        desk.app.deck.live_session = false;
        desk.app.deck.installer_available = true;
        desk.app.request_live_installer();
        assert!(!desk.app.deck.installer_requested);

        // Enable live_session and open System > Storage (index 3).
        desk.app.deck.live_session = true;
        desk.app.deck.installer_available = true;
        system_panel(&mut desk, 3);
        wait_system(&mut desk);
        desk.choose("Install WrOS to disk · encrypted live installer");
        assert_eq!(desk.app.deck.shell.nav.current(), Route::InstallerConfirm);
        assert!(desk.shows("Cancel and remain in the live writing session"));

        // Default selection is Cancel (row 0).
        desk.key(KeyCode::Enter);
        assert_eq!(
            desk.app.deck.shell.nav.current(),
            Route::Panel(crate::app::shell::Panel::Storage)
        );
        assert!(!desk.app.deck.installer_requested);

        // Open confirmation again and choose Start encrypted WrOS installer (row 1).
        desk.choose("Install WrOS to disk · encrypted live installer");
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert!(desk.app.deck.installer_requested);
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary), secondary);

        // Reset flag and verify source conflict blocks installer handoff.
        desk.app.deck.installer_requested = false;
        for _ in 0..3 {
            desk.key(KeyCode::Esc);
        }
        assert_eq!(desk.app.overlay, Overlay::None);
        desk.typed("Unsaved live edit with external conflict. ");
        fs::write(&note, "External file modification on live storage.\n").unwrap();
        desk.app.request_live_installer();
        assert!(!desk.app.deck.installer_requested);
        assert!(
            desk.app
                .deck
                .shell
                .notices
                .latest()
                .unwrap()
                .contains("unsaved buffers or source conflicts")
        );
    }
}

#[test]
fn manual_clock_form_default_cancel_and_verified_apply_preserve_both_editors_at_four_sizes() {
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };
    use wros_sys::{Backend, Reply, Request, Simulated};
    struct ClockBackend {
        calls: Arc<Mutex<Vec<Request>>>,
        fail: Arc<AtomicBool>,
        simulator: Simulated,
    }
    impl Backend for ClockBackend {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.calls.lock().unwrap().push(request.clone());
            if matches!(request, Request::SetLocalClock(_)) && self.fail.load(Ordering::Relaxed) {
                anyhow::bail!("clock authorization unavailable");
            }
            self.simulator.request(request)
        }
    }
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) =
            secondary_book(&format!("manual-clock-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        let calls = Arc::new(Mutex::new(vec![]));
        let fail = Arc::new(AtomicBool::new(false));
        desk.app.deck.use_test_backend(Box::new(ClockBackend {
            calls: calls.clone(),
            fail: fail.clone(),
            simulator: Simulated::laptop(),
        }));
        desk.typed("Original manual clock draft. ");
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary);
        let secondary = desk.app.view_position(Pane::Secondary);

        system_panel(&mut desk, 4);
        wait_system(&mut desk);
        desk.choose("Set the clock by hand (turns network time off)");
        assert_eq!(desk.app.deck.shell.nav.current(), Route::ManualClock);

        // Invalid datetime is rejected before opening confirmation.
        desk.app.paste("2026-13-40 99:00");
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Enter);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::ManualClock);
        assert!(desk.shows("Unavailable:"));

        // Valid datetime advances to default-Cancel confirmation.
        desk.key(KeyCode::Home);
        desk.key(KeyCode::Delete);
        desk.app.paste("2026-11-01 09:30");
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Enter);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::ManualClockConfirm);
        assert!(desk.shows("Cancel manual clock change"));
        desk.key(KeyCode::Enter); // Default Cancel sends no SetLocalClock request.
        assert_eq!(desk.app.deck.shell.nav.current(), Route::ManualClock);
        assert!(
            !calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::SetLocalClock(_)))
        );

        // Confirm with simulated failure keeps the confirmation route open.
        desk.key(KeyCode::Enter);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::ManualClockConfirm);
        desk.key(KeyCode::Down);
        fail.store(true, Ordering::Relaxed);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert!(desk.shows("clock authorization unavailable"));
        assert_eq!(desk.app.deck.shell.nav.current(), Route::ManualClockConfirm);

        // Confirm with working service applies and returns to DateTime panel.
        fail.store(false, Ordering::Relaxed);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(
            desk.app.deck.shell.nav.current(),
            Route::Panel(crate::app::shell::Panel::DateTime)
        );
        assert!(desk.shows_wrapped("Clock set to 2026-11-01 09:30:00; network time is off"));
        // Network time can be switched back on from the same panel.
        wait_system(&mut desk);
        assert!(desk.shows("Network time: off"));
        desk.choose("Use network time again (sets the clock automatically)");
        wait_system(&mut desk);
        assert!(
            calls
                .lock()
                .unwrap()
                .iter()
                .any(|r| matches!(r, Request::UseNetworkTime))
        );
        assert!(desk.shows("Network time is on"));
        wait_system(&mut desk);
        assert!(desk.shows("Network time: on"));
        assert!(!desk.shows("Use network time again"));
        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary), secondary);
    }
}

#[test]
fn sound_and_volume_panel_controls_and_keyboard_wizard_alias_registration_preserve_both_editors_at_four_sizes()
 {
    use wros_sys::Simulated;
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) =
            secondary_book(&format!("sound-kbd-wizard-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        desk.app
            .deck
            .use_test_backend(Box::new(Simulated::laptop()));
        desk.typed("Draft preserved across sound and keyboard wizard. ");
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary);
        let secondary = desk.app.view_position(Pane::Secondary);

        // Interface > First-run keyboard layout wizard.
        desk.app.open_settings();
        desk.draw();
        desk.key(KeyCode::Home);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert_eq!(
            desk.app.deck.shell.nav.current(),
            Route::Category(Category::Interface)
        );
        desk.choose("Keyboard");
        desk.choose("First-run keyboard layout wizard · registered maps only");
        assert_eq!(desk.app.deck.shell.nav.current(), Route::KeyboardWizard);
        desk.key(KeyCode::Enter); // Cycle base layout from QWERTY to Colemak.
        assert!(desk.shows("Colemak (home-row ARST / NEIO)"));
        desk.key(KeyCode::Down); // Select alias field.
        desk.app.paste("writer-colemak");
        desk.key(KeyCode::Enter); // Advances to Register local alias row.
        desk.key(KeyCode::Enter); // Registers alias.
        assert_eq!(desk.app.deck.shell.custom_keymaps.len(), 1);
        assert_eq!(desk.app.deck.shell.custom_keymaps[0].name, "writer-colemak");
        desk.key(KeyCode::Esc);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::KeyboardPage);

        // Release builds have no audio playback, but the volume control is the system's.
        desk.key(KeyCode::Esc);
        desk.key(KeyCode::Esc);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert_eq!(
            desk.app.deck.shell.nav.current(),
            Route::Category(Category::System)
        );
        desk.choose("Sound and volume");
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::SoundView);
        assert_eq!(
            desk.app
                .deck
                .shell
                .audio_status
                .as_ref()
                .and_then(|a| a.volume_percent),
            Some(70)
        );
        desk.choose("Volume +10%");
        wait_system(&mut desk);
        assert_eq!(
            desk.app
                .deck
                .shell
                .audio_status
                .as_ref()
                .and_then(|a| a.volume_percent),
            Some(80)
        );
        desk.choose("Mute sound output");
        wait_system(&mut desk);
        assert_eq!(
            desk.app.deck.shell.audio_status.as_ref().map(|a| a.muted),
            Some(true)
        );

        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary), secondary);
    }
}

#[test]
fn suspend_saves_and_arms_the_console_handoff_at_four_sizes() {
    use wros_sys::Simulated;
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut desk, note) =
            secondary_book(&format!("pre-sleep-lock-{width}"), width, height, true);
        choose_secondary(&mut desk, &note);
        desk.app
            .deck
            .use_test_backend(Box::new(Simulated::laptop()));
        desk.typed("Draft preserved across pre-sleep lock verification. ");
        let original = desk.app.editor.text();
        let primary = desk.app.view_position(Pane::Primary);
        let secondary = desk.app.view_position(Pane::Secondary);

        desk.app.deck.lock_available = true;
        system_panel(&mut desk, 2);
        wait_system(&mut desk);
        desk.app.deck.suspend_available = true;
        assert!(desk.app.request_suspend());
        assert!(desk.app.deck.lock_requested && desk.app.deck.suspend_requested);
        assert_eq!(desk.app.project.dirty_count(), 0);

        assert_eq!(desk.app.editor.text(), original);
        assert_eq!(desk.app.view_position(Pane::Primary), primary);
        assert_eq!(desk.app.view_position(Pane::Secondary), secondary);
    }
}

/// A project in the private home's Documents, as the shelf finds it.
fn documents_project(name: &str, old_names: bool) -> PathBuf {
    let root = grimoire_core::paths::home().join("Documents").join(name);
    fs::create_dir_all(&root).unwrap();
    project::scaffold(&root).unwrap();
    if old_names {
        grimoire_core::project_files::restore_legacy(&root).unwrap();
    }
    fs::canonicalize(root).unwrap()
}

#[test]
fn going_back_to_rc21_renames_projects_back_first() {
    // Going back renames projects in ~/Documents: only ever in a private home.
    if !music_test_home("going_back_to_rc21_renames_projects_back_first") {
        return;
    }
    let renamed = documents_project("Alpha", false);
    let already_old = documents_project("Beta", true);
    let open = fs::canonicalize(book("go-back-names", true)).unwrap();
    let mut desk = Desk::open(open.clone(), 120, 30);
    let world = UpdateWorld::install(&mut desk);
    world.sim.lock().unwrap().recovery.previous_version = Some("wros 0.1.0~rc21".into());
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    desk.app.refresh_recovery();
    wait_system(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Go back to wros 0.1.0~rc21");
    assert!(
        desk.shows("Renames 2 projects' files back to the names wros 0.1.0~rc21 reads"),
        "{}",
        desk.rows().join("\n")
    );
    assert!(
        renamed.join("project.toml").is_file(),
        "nothing moves before confirming"
    );

    desk.choose("Go back to wros 0.1.0~rc21 · installs at the next restart");
    wait_system(&mut desk);
    assert_eq!(world.count(|r| *r == Request::GoBackToPreviousVersion), 1);
    for root in [&renamed, &open] {
        assert!(root.join("novel.toml").is_file(), "{}", root.display());
        assert!(!root.join("project.toml").exists(), "{}", root.display());
    }
    assert!(already_old.join("novel.toml").is_file());
    // Nothing renames them forward again before the restart.
    desk.app.names_checked = None;
    desk.app.tick_project_names();
    assert!(open.join("novel.toml").is_file());
}

#[test]
fn going_back_to_rc22_or_later_renames_nothing() {
    if !music_test_home("going_back_to_rc22_or_later_renames_nothing") {
        return;
    }
    let project = documents_project("Gamma", false);
    let mut desk = Desk::open(book("go-back-rc22", true), 120, 30);
    let world = UpdateWorld::install(&mut desk);
    world.sim.lock().unwrap().recovery.previous_version = Some("wros 0.1.0~rc22".into());
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    desk.app.refresh_recovery();
    wait_system(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Go back to wros 0.1.0~rc22");
    assert!(!desk.shows("Renames"), "{}", desk.rows().join("\n"));
    desk.choose("Go back to wros 0.1.0~rc22 · installs at the next restart");
    wait_system(&mut desk);
    assert!(project.join("project.toml").is_file());
}

#[test]
fn going_back_is_offered_only_with_a_kept_version_and_asks_before_staging() {
    // Going back can rename projects in ~/Documents: only ever in a private home.
    if !music_test_home("going_back_is_offered_only_with_a_kept_version_and_asks_before_staging") {
        return;
    }
    let mut desk = Desk::open(book("update-go-back", true), 120, 30);
    let world = UpdateWorld::install(&mut desk);
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    desk.app.refresh_recovery();
    wait_system(&mut desk);
    assert!(!desk.shows("Go back to"), "{}", desk.rows().join("\n"));

    world.sim.lock().unwrap().recovery.previous_version = Some("wros 0.1.0~rc4".into());
    desk.app.refresh_recovery();
    wait_system(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Go back to wros 0.1.0~rc4");
    assert_eq!(route(&desk), Route::GoBackConfirm);
    assert_eq!(
        world.count(|r| *r == Request::GoBackToPreviousVersion),
        0,
        "nothing is staged before the writer confirms"
    );
    assert!(
        desk.shows("Stay on this version"),
        "{}",
        desk.rows().join("\n")
    );
    desk.choose("Go back to wros 0.1.0~rc4 · installs at the next restart");
    wait_system(&mut desk);
    assert_eq!(world.count(|r| *r == Request::GoBackToPreviousVersion), 1);
    assert_eq!(route(&desk), Route::UpdateStaged);
}

#[test]
fn a_new_version_on_probation_reports_ready_once_after_the_first_screen() {
    for probation in [true, false] {
        let mut desk = Desk::open(book(&format!("update-ready-{probation}"), true), 120, 30);
        let world = UpdateWorld::install(&mut desk);
        world.sim.lock().unwrap().recovery.probation = probation;
        desk.app.deck.online_updates = true;
        desk.app.tick_deck();
        assert!(
            !desk.app.deck.busy,
            "nothing is read the moment the session starts"
        );
        desk.app.deck.shell.update_flow.health_at = Some(std::time::Instant::now());
        for _ in 0..3 {
            desk.app.tick_deck();
            wait_system(&mut desk);
        }
        assert_eq!(
            world.count(|r| *r == Request::ReportUpdateReady),
            usize::from(probation)
        );
    }
}

#[test]
fn after_going_back_by_itself_wros_says_so_after_login() {
    let mut desk = Desk::open(book("update-went-back", true), 120, 30);
    let world = UpdateWorld::install(&mut desk);
    {
        let mut sim = world.sim.lock().unwrap();
        sim.recovery.went_back = true;
        sim.recovery.went_back_automatically = true;
    }
    desk.app.deck.online_updates = true;
    desk.app.deck.shell.update_flow.health_at = Some(std::time::Instant::now());
    desk.app.tick_deck();
    wait_system(&mut desk);
    assert!(
        desk.app
            .deck
            .note
            .contains("went back to the previous version"),
        "{}",
        desk.app.deck.note
    );
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    assert!(
        desk.shows("WrOS went back to this version"),
        "{}",
        desk.rows().join("\n")
    );
}

#[test]
fn the_writer_changes_their_password_from_local_accounts_without_it_reaching_the_screen() {
    // #121: three hidden fields; a mismatch is refused here; the secrets go only in the request.
    use wros_sys::Simulated;
    for (width, height) in [(80, 24), (120, 40)] {
        let mut desk = Desk::open(
            book(&format!("password-change-{width}"), true),
            width,
            height,
        );
        desk.app
            .deck
            .use_test_backend(Box::new(Simulated::laptop()));
        desk.app.open_settings();
        for _ in 0..3 {
            desk.key(KeyCode::Down);
        }
        desk.key(KeyCode::Enter);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::LocalAccounts);
        assert!(!desk.shows("not available here yet"));
        desk.choose("Change your password");
        assert_eq!(desk.app.deck.shell.nav.current(), Route::ChangePassword);
        assert!(desk.shows("Current password:"));
        let rows = desk.app.deck.shell.password_form.as_ref().unwrap().rows();
        assert!(
            rows.iter()
                .any(|r| r.contains("disk password at start-up stays the same"))
        );
        desk.typed("OldPass-λ1");
        desk.key(KeyCode::Enter);
        desk.typed("NewPass-λ2");
        desk.key(KeyCode::Enter);
        desk.typed("NewPass-λ3");
        assert!(!desk.shows("OldPass") && !desk.shows("NewPass"));
        assert!(desk.shows("[hidden]"));
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        assert!(
            desk.shows("differ"),
            "a mismatch is caught before anything is sent"
        );
        assert!(!desk.app.deck.busy);
        // The repeat was cleared; type it again and change.
        desk.key(KeyCode::Down);
        desk.typed("NewPass-λ2");
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Down);
        desk.key(KeyCode::Enter);
        wait_system(&mut desk);
        assert!(desk.shows("SIMULATED: password changed."));
        assert_eq!(desk.app.deck.shell.nav.current(), Route::LocalAccounts);
        assert!(desk.app.deck.shell.password_form.is_none());
        // Escape discards a half-typed form.
        desk.choose("Change your password");
        desk.typed("half");
        desk.key(KeyCode::Esc);
        assert_eq!(desk.app.deck.shell.nav.current(), Route::LocalAccounts);
        assert!(desk.app.deck.shell.password_form.is_none());
        close_settings(&mut desk);
    }
}

// ---- the Settings box (rc13) ----------------------------------------------

#[test]
fn settings_opens_as_a_box_with_the_page_visible_around_it() {
    let mut d = Desk::open(book("settings-box", true), 120, 40);
    d.key(KeyCode::Tab);
    d.app.open_settings();
    d.draw();
    let area = d.app.settings_area.get();
    assert!(area.width < 120 && area.height < 39, "{area:?}");
    assert!(
        area.y >= 1 && area.bottom() < 40,
        "clear of the bar and the status line"
    );
    let rows = d.rows();
    assert!(
        rows[0].contains("File  Edit"),
        "the bar stays: {:?}",
        rows[0]
    );
    assert!(
        rows.iter().any(|r| r.contains("Project Format")),
        "the outline shows beside it"
    );
    assert!(
        rows[39].contains("today"),
        "the status line stays: {:?}",
        rows[39]
    );
    // Its look: the shared bold title and shaded marker.
    assert!(d.shows("▸ Writing"), "{}", rows.join("\n"));
}

#[test]
fn settings_covers_the_screen_only_when_it_must() {
    let screen = ratatui::layout::Rect::new(0, 0, 80, 24);
    let boxed = crate::app::shell::settings_box(screen, 8, 30);
    assert!(boxed.width < 80 && boxed.height < 24, "{boxed:?}");
    let small = ratatui::layout::Rect::new(0, 0, 60, 20);
    assert_eq!(crate::app::shell::settings_box(small, 8, 30), small);
    let long = crate::app::shell::settings_box(screen, 60, 30);
    assert!(
        long.y >= 1 && long.bottom() <= 23,
        "a long page scrolls inside: {long:?}"
    );
}

#[test]
fn battery_and_power_is_still_the_third_row_under_system() {
    use crate::app::shell::{Panel, menu};
    let system = menu()
        .iter()
        .find(|(group, _)| *group == Route::Category(Category::System))
        .map(|(_, pages)| *pages)
        .unwrap();
    assert_eq!(system[2], Route::Panel(Panel::Power));
}

#[test]
fn settings_rows_take_the_mouse() {
    let mut d = Desk::open(book("settings-mouse", true), 120, 40);
    d.app.open_settings();
    d.draw();
    let hit = |d: &Desk, i: usize| {
        d.app
            .settings_hits
            .borrow()
            .iter()
            .find(|(_, at)| *at == i)
            .map(|(r, _)| *r)
            .unwrap()
    };
    // Hover lights a row, the wheel moves it, a click opens it.
    let system = hit(&d, 2);
    d.app.settings_hover(system.x + 3, system.y);
    assert_eq!(d.app.deck.shell.nav.selected(), 2);
    d.app.on_scroll(system.x + 3, system.y, false);
    assert_eq!(d.app.deck.shell.nav.selected(), 1);
    d.app.on_click(system.x + 3, system.y);
    d.draw();
    assert_eq!(
        d.app.deck.shell.nav.current(),
        Route::Category(Category::System)
    );
    // A click outside the box closes Settings, and reaches nothing under it.
    let sel = d.app.sel;
    d.app.on_click(1, 20);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(d.app.sel, sel);
}

#[test]
fn music_is_the_last_settings_group() {
    let menu = crate::app::shell::menu();
    let children = |route: Route| {
        menu.iter()
            .find(|(r, _)| *r == route)
            .map(|(_, c)| c.to_vec())
            .unwrap()
    };
    let groups = children(Route::Settings);
    assert_eq!(groups.last(), Some(&Route::Category(Category::Music)));
    assert_eq!(groups.len(), 6);
    assert_eq!(
        children(Route::Category(Category::Interface)),
        [Route::LookPage, Route::KeyboardPage]
    );
    assert_eq!(
        children(Route::Category(Category::Music)),
        [Route::MusicPage]
    );
    // Power stays third under System: the lock VM test reaches it by position.
    assert_eq!(
        children(Route::Category(Category::System))[2],
        Route::Panel(crate::app::shell::Panel::Power)
    );
}

#[test]
fn signing_out_from_the_music_view_forgets_the_server() {
    if !music_test_home("signing_out_from_the_music_view_forgets_the_server") {
        return;
    }
    let cfg = music::Config {
        source: music::Source::Jellyfin,
        server: "http://jellyfin.local:8096".into(),
        api_key: "token".into(),
        user_id: "reader".into(),
        ..music::Config::default()
    };
    cfg.save().unwrap();
    let mut desk = Desk::open(book("music-view-signout", true), 140, 42);
    desk.app.music = music::Music::dormant(cfg);
    desk.app.pane_mode = crate::scene::Mode::Music;
    while desk.app.focus != Focus::Clearing {
        desk.key(KeyCode::Tab);
    }
    desk.draw();
    assert!(
        desk.shows("Sign out of Jellyfin"),
        "{}",
        desk.rows().join("\n")
    );
    desk.keys(&[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
    let cfg = music::Config::load();
    assert_eq!(cfg.source, music::Source::Jellyfin);
    assert!(cfg.server.is_empty() && cfg.api_key.is_empty() && cfg.user_id.is_empty());
    desk.draw();
    assert!(desk.shows("Sign in to Jellyfin…"));
}

/// The stand-in for Drive's copies, and how the page finds it.
#[cfg(target_os = "linux")]
fn copy_stub(desk: &mut Desk) -> tempfile::TempDir {
    // Keep the stand-in outside the project it is asked to copy.
    let dir = tempfile::tempdir().unwrap();
    let (script, env) = crate::drive_shelf::tests::drive(dir.path());
    let sync = &mut desk.app.deck.shell.backup.sync;
    (sync.script, sync.env) = (Some(script), env);
    desk.app.deck.shell.backup.status.google_connected = true;
    crate::book_file::give(&desk.root).unwrap();
    desk.app.book_file = crate::book_file::BookFile::start(&desk.root);
    dir
}

#[cfg(target_os = "linux")]
fn wait_copies(desk: &mut Desk) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.shell.backup.copies.is_running() {
        assert!(std::time::Instant::now() < end);
        desk.app.tick_deck();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    desk.draw();
}

#[cfg(target_os = "linux")]
#[test]
fn r4_app_stop_copies_stays_selected_after_completion() {
    if !shelf_home("shell_ui_tests::r4_app_stop_copies_stays_selected_after_completion") {
        return;
    }
    let mut desk = Desk::open(book("copy-stop-row", true), 120, 60);
    let _drive = copy_stub(&mut desk);
    desk.app.agree_to_copies(true);
    assert!(desk.app.deck.shell.backup.copies.is_running());
    desk.app.open_settings();
    desk.app.deck.shell.nav.open(Route::Backups);
    desk.draw();
    for _ in 0..30 {
        if desk.shows("▸ Stop keeping a complete copy") {
            break;
        }
        desk.key(KeyCode::Down);
    }
    assert!(desk.shows("▸ Stop keeping a complete copy"));
    wait_copies(&mut desk);
    desk.key(KeyCode::Enter);
    assert!(!desk.app.deck.shell.backup.copies.agreed());
}

#[cfg(target_os = "linux")]
#[test]
fn a_complete_copy_says_when_its_size_leaves_something_out() {
    use std::os::unix::fs::PermissionsExt as _;
    if !shelf_home("shell_ui_tests::a_complete_copy_says_when_its_size_leaves_something_out") {
        return;
    }
    for (mode, says) in [(0o700, "That is about"), (0o000, "That is at least")] {
        let root = book("copies-size", true);
        let shut = root.join("images/shut");
        fs::create_dir_all(&shut).unwrap();
        fs::set_permissions(&shut, fs::Permissions::from_mode(mode)).unwrap();
        let mut desk = Desk::open(root, 120, 60);
        let _drive = copy_stub(&mut desk);
        desk.app.open_settings();
        desk.app.deck.shell.nav.open(Route::Backups);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while desk.app.deck.shell.backup.copies.room().is_none() {
            assert!(std::time::Instant::now() < end, "it was never added up");
            desk.app.tick_deck();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        desk.draw();
        let rows = desk.rows().join("\n");
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(rows.contains(says), "{rows}");
        assert_eq!(rows.contains("can't be read"), mode == 0, "{rows}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_complete_copy_is_made_only_after_a_yes_and_can_be_stopped() {
    // The other projects come from the Documents folder.
    if !shelf_home("shell_ui_tests::a_complete_copy_is_made_only_after_a_yes_and_can_be_stopped") {
        return;
    }
    let mut desk = Desk::open(book("copies-yes", true), 120, 60);
    let drive = copy_stub(&mut desk);
    let dir = drive.path();
    desk.app.deck.shell.backup.copies.now();
    desk.app.tick_deck();
    // One that had begun wouldn't have asked Drive for anything yet.
    assert!(
        !desk.app.deck.shell.backup.copies.is_running(),
        "nobody said yes"
    );
    assert!(desk.app.final_copy_done());
    desk.app.open_settings();
    desk.app.deck.shell.nav.open(Route::Backups);
    desk.draw();
    assert!(desk.shows("anyone in your Google account can read it."));
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while desk.app.deck.shell.backup.copies.room().is_none() {
        assert!(std::time::Instant::now() < end, "it was never added up");
        desk.app.tick_deck();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    desk.draw();
    let rows = desk.rows().join("\n");
    assert!(
        rows.contains("That is about") && !rows.contains("about 0"),
        "{rows}"
    );
    assert!(!dir.join("asked").exists(), "nobody said yes");
    desk.key(KeyCode::Home);
    desk.choose("Keep a complete copy of everything on Google Drive");
    desk.draw();
    assert!(
        desk.shows("Complete copy: Copying"),
        "{}",
        desk.rows().join("\n")
    );
    wait_copies(&mut desk);
    assert!(
        desk.shows("Complete copy: Complete · last copy"),
        "{}",
        desk.rows().join("\n")
    );
    let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
    assert!(asked.contains("/book-") && asked.contains("/copy-00000001-"));
    desk.key(KeyCode::Home);
    desk.choose("Stop keeping a complete copy");
    assert!(desk.shows("Keep a complete copy of everything on Google Drive"));
    std::fs::remove_file(dir.join("asked")).unwrap();
    desk.app.deck.shell.backup.copies.now();
    desk.app.tick_deck();
    assert!(!desk.app.deck.shell.backup.copies.is_running());
    assert!(!dir.join("asked").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_second_edit_before_retrying_quit_gets_a_final_copy() {
    if !shelf_home("shell_ui_tests::a_second_edit_before_retrying_quit_gets_a_final_copy") {
        return;
    }
    let mut desk = Desk::open(book("copies-retry", true), 120, 60);
    let drive = copy_stub(&mut desk);
    let dir = drive.path();
    desk.app.agree_to_copies(true);
    wait_copies(&mut desk);
    desk.app.focus = Focus::Editor;
    desk.typed("A lamp. ");
    assert!(!desk.app.try_quit());
    wait_copies(&mut desk);
    std::fs::remove_file(dir.join("asked")).unwrap();
    // No periodic tick between the next edit and Quit.
    desk.typed("A wick. ");
    assert!(!desk.app.try_quit());
    wait_copies(&mut desk);
    assert!(desk.app.try_quit());
    let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
    assert!(asked.contains("/book-"), "{asked}");
    let words = words_in_the_copy(&desk, dir);
    assert!(
        words.contains("A lamp.") && words.contains("A wick."),
        "{words}"
    );
}

/// The words are kept on this computer then, so nothing has to wait for them.
#[cfg(target_os = "linux")]
#[test]
fn a_project_whose_folder_is_away_holds_up_neither_quitting_nor_shutting_down() {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, PowerAction, Reply, Request, Simulated};
    struct Recorded(Arc<Mutex<Vec<Request>>>, Simulated);
    impl Backend for Recorded {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.0.lock().unwrap().push(request.clone());
            self.1.request(request)
        }
    }
    if !shelf_home(
        "shell_ui_tests::a_project_whose_folder_is_away_holds_up_neither_quitting_nor_shutting_down",
    ) {
        return;
    }
    for shut_down in [false, true] {
        let root = book(&format!("copies-away-{shut_down}"), true);
        let mut desk = Desk::open(root.clone(), 120, 60);
        let _drive = copy_stub(&mut desk);
        let calls = Arc::new(Mutex::new(Vec::new()));
        desk.app
            .deck
            .use_test_backend(Box::new(Recorded(calls.clone(), Simulated::laptop())));
        desk.app.open_system_settings();
        wait_system(&mut desk);
        desk.app.overlay = Overlay::None;
        // As on a laptop, the yes isn't in the project's folder.
        let state = tempfile::tempdir().unwrap();
        desk.app.deck.shell.backup.copies = crate::copies::Copier::new(state.path());
        desk.app.agree_to_copies(true);
        wait_copies(&mut desk);
        let away = root.with_extension("away");
        fs::rename(&root, &away).unwrap();
        desk.app.focus = Focus::Editor;
        desk.typed("A lamp. ");
        if shut_down {
            desk.app.overlay = Overlay::Deck(Page::Power {
                action: PowerAction::Shutdown,
                yes: true,
            });
            desk.key(KeyCode::Enter);
            assert!(desk.app.deck.power_wait.is_some(), "{}", desk.app.msg);
            // What is written while it waits still comes first.
            desk.app.overlay = Overlay::None;
            desk.app.focus = Focus::Editor;
            desk.typed("A wick. ");
            desk.app.tick_deck();
            assert!(desk.app.msg.contains("you went back to writing"));
            wait_copies(&mut desk);
            desk.app.overlay = Overlay::Deck(Page::Power {
                action: PowerAction::Shutdown,
                yes: true,
            });
            desk.key(KeyCode::Enter);
            let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while desk.app.deck.power_wait.is_some() || desk.app.deck.busy {
                assert!(std::time::Instant::now() < end, "{}", desk.app.msg);
                desk.app.tick_deck();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let calls = calls.lock().unwrap();
            assert!(
                calls.contains(&Request::Power(PowerAction::Shutdown)),
                "{}",
                desk.app.msg
            );
        } else {
            assert!(!desk.app.try_quit(), "the last copy comes first");
            wait_copies(&mut desk);
            desk.app.tick_deck();
            assert!(desk.app.try_quit(), "{}", desk.app.msg);
        }
        assert!(desk.app.project.dirty_count() > 0);
        assert!(desk.app.parting_words().is_some());
        fs::rename(&away, &root).unwrap();
    }
}

#[cfg(target_os = "linux")]
#[test]
fn copy_everything_now_takes_the_words_just_typed() {
    if !shelf_home("shell_ui_tests::copy_everything_now_takes_the_words_just_typed") {
        return;
    }
    let mut desk = Desk::open(book("copies-typed", true), 120, 60);
    let drive = copy_stub(&mut desk);
    desk.app.focus = Focus::Editor;
    desk.typed("A lamp. ");
    desk.app.agree_to_copies(true);
    wait_copies(&mut desk);
    let words = words_in_the_copy(&desk, drive.path());
    assert!(words.contains("A lamp."), "{words}");
    desk.typed("A wick. ");
    desk.app.copy_now();
    wait_copies(&mut desk);
    let words = words_in_the_copy(&desk, drive.path());
    assert!(words.contains("A wick."), "{words}");
}

/// What the open scene says in the newest copy on Google Drive.
#[cfg(target_os = "linux")]
fn words_in_the_copy(desk: &Desk, dir: &std::path::Path) -> String {
    let (script, env) = crate::drive_shelf::tests::drive(dir);
    let shelf = crate::drive_shelf::DriveShelf::new(script, env, Default::default());
    let copy = grimoire_copy::look(&shelf)
        .unwrap()
        .found
        .remove(0)
        .manifest;
    let tmp = tempfile::tempdir().unwrap();
    let got = tmp.path().join("got");
    let restored = tmp.path().join("restored");
    grimoire_copy::fetch(&shelf, &copy, &got, &mut |_| true).unwrap();
    grimoire_copy::unfold(&got, &restored).unwrap();
    let scene = desk.app.project.nodes[desk.app.open.unwrap()]
        .path
        .strip_prefix(&desk.app.project.root)
        .unwrap();
    std::fs::read_to_string(restored.join(scene)).unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn quitting_copies_the_last_words_first() {
    // The other projects come from the Documents folder.
    if !shelf_home("shell_ui_tests::quitting_copies_the_last_words_first") {
        return;
    }
    let mut desk = Desk::open(book("copies-quit", true), 120, 60);
    let drive = copy_stub(&mut desk);
    let dir = drive.path();
    desk.app.agree_to_copies(true);
    wait_copies(&mut desk);
    std::fs::remove_file(dir.join("asked")).unwrap();
    desk.app.focus = Focus::Editor;
    desk.typed("Zanzibar. ");
    assert!(!desk.app.try_quit(), "the copy is under way");
    assert!(desk.app.msg.contains("Copying your words to Google Drive"));
    wait_copies(&mut desk);
    assert!(desk.app.try_quit());
    let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
    assert!(asked.contains("/book-"), "{asked}");
    assert!(words_in_the_copy(&desk, dir).contains("Zanzibar."));
    // Drive that can't be reached doesn't keep anyone here.
    let said = r#"{"ok":true,"data":{"trouble":"offline","why":"Why."}}"#;
    std::fs::write(dir.join("says"), said).unwrap();
    desk.typed("Again. ");
    desk.app.tick_deck();
    assert!(!desk.app.try_quit());
    wait_copies(&mut desk);
    assert!(desk.app.try_quit());
}

#[cfg(target_os = "linux")]
#[test]
fn a_nearly_empty_battery_waits_with_copying() {
    // The other projects come from the Documents folder.
    if !shelf_home("shell_ui_tests::a_nearly_empty_battery_waits_with_copying") {
        return;
    }
    let mut desk = Desk::open(book("copies-battery", true), 120, 60);
    let drive = copy_stub(&mut desk);
    desk.app.deck.gauges.battery = Some(15);
    desk.app.agree_to_copies(true);
    assert!(!desk.app.deck.shell.backup.copies.is_running());
    desk.app.deck.gauges.battery = Some(60);
    desk.app.tick_copies();
    assert!(desk.app.deck.shell.backup.copies.is_running());
    wait_copies(&mut desk);
    assert!(drive.path().join("asked").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn a_project_comes_back_from_the_page() {
    // The other projects come from the Documents folder.
    if !shelf_home("shell_ui_tests::a_project_comes_back_from_the_page") {
        return;
    }
    let mut desk = Desk::open(book("bring-back", true), 120, 60);
    let _drive = copy_stub(&mut desk);
    let wait = |desk: &mut Desk| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while desk.app.deck.shell.backup.back.is_busy() {
            assert!(std::time::Instant::now() < end);
            desk.app.tick_deck();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        desk.draw();
    };
    desk.app.open_settings();
    desk.app.deck.shell.nav.open(Route::BringBack);
    desk.choose("See which copies are on Google Drive");
    wait(&mut desk);
    assert!(desk.shows("There are no complete copies on Google Drive."));
    desk.app.agree_to_copies(true);
    wait_copies(&mut desk);
    desk.key(KeyCode::Home);
    desk.choose("Look again");
    wait(&mut desk);
    let title = crate::books::title(&desk.root);
    let row = desk.rows().into_iter().find(|r| r.contains(" · from "));
    let row = row.unwrap_or_else(|| panic!("{}", desk.rows().join("\n")));
    assert!(row.contains(&format!("{title} · ")), "{row}");
    desk.key(KeyCode::Home);
    desk.choose(&format!("{title} · "));
    wait(&mut desk);
    assert!(
        desk.app.msg.starts_with("The project is back, in "),
        "{}",
        desk.app.msg
    );
}

#[test]
fn r3_app_checkpoint_notice() {
    if !shelf_home("shell_ui_tests::r3_app_checkpoint_notice") {
        return;
    }
    let mut desk = Desk::open(book("checkpoint", true), 100, 30);
    let world = UpdateWorld::install(&mut desk);
    world.sim.lock().unwrap().staged_live = true;
    system_panel(&mut desk, 5);
    wait_system(&mut desk);
    reach_confirm(&mut desk);
    set_backup(&mut desk, true, true);
    desk.choose("Stage this update");
    wait_system(&mut desk);
    desk.app.productivity.unrecorded.added = 1;
    desk.choose("Install now");
    wait_system(&mut desk);
    assert_eq!(world.count(|r| *r == Request::ApplyStagedUpdate), 0);
    assert!(
        !desk.app.deck.note.contains("unsaved buffers"),
        "{}",
        desk.app.deck.note
    );
}
