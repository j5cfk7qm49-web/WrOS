//! The page a new writer meets first.

use super::*;

const WAYS: [&str; 5] = [
    "Start writing",
    "Start a new project",
    "Bring in work you have",
    "Open another project",
    "Take the tour",
];

fn at_the_door(tag: &str, w: u16, h: u16) -> Desk {
    let mut d = Desk::open(book(tag, true), w, h);
    d.app.open_welcome();
    d.draw();
    d
}

fn at_door(d: &Desk) -> bool {
    matches!(d.app.overlay, Overlay::Welcome { .. })
}

#[test]
fn every_way_in_is_on_the_page_at_any_size() {
    let mut d = at_the_door("door-sizes", 80, 24);
    for (w, h) in [(80, 24), (120, 35), (200, 60), (60, 16), (40, 12), (34, 8)] {
        d.resize(w, h);
        for way in WAYS {
            assert!(d.shows(way), "{way} at {w}x{h}:\n{}", d.screen());
        }
        assert!(d.shows("Enter go"), "{w}x{h}:\n{}", d.screen());
        assert!(!d.shows("Chapter One"), "{w}x{h}:\n{}", d.screen());
    }
    // In a window with fewer rows than ways, the picked one is always seen.
    d.resize(40, 5);
    for want in WAYS {
        assert!(d.shows(&format!("▸ {want}")), "{want}:\n{}", d.screen());
        d.key(KeyCode::Down);
    }
    for (w, h) in [(3, 2), (1, 1), (12, 4), (200, 3)] {
        d.resize(w, h);
        d.key(KeyCode::Down);
    }
}

/// Nothing has to be answered: a key the page has no use for works as if
/// the page weren't there.
#[test]
fn any_other_key_closes_the_page_and_does_what_it_does_on_the_desk() {
    let mut there = Desk::open(book("door-plain", true), 120, 35);
    let mut d = at_the_door("door-aside", 120, 35);
    for code in [KeyCode::Tab, KeyCode::F(10), KeyCode::Char('/')] {
        d.app.open_welcome();
        d.key(code);
        there.key(code);
        assert!(!at_door(&d), "{code:?}");
        assert_eq!(d.app.focus, there.app.focus, "{code:?}");
        assert_eq!(
            std::mem::discriminant(&d.app.overlay),
            std::mem::discriminant(&there.app.overlay),
            "{code:?}"
        );
        for desk in [&mut d, &mut there] {
            desk.key(KeyCode::Esc);
            desk.app.overlay = Overlay::None;
        }
    }
    d.app.focus = Focus::Editor;
    d.app.open_welcome();
    d.typed("Straight in.");
    assert!(d.app.commit_saves());
    let scene = fs::read_to_string(first_scene(&d.root)).unwrap();
    assert!(scene.contains("Straight in."), "not a letter lost: {scene}");
}

#[test]
fn every_way_goes_where_it_says_by_key_and_by_mouse() {
    let mut d = at_the_door("door-ways", 120, 35);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(d.app.focus, Focus::Editor);
    for by_mouse in [false, true] {
        for (n, way) in WAYS.iter().enumerate().skip(1) {
            d.app.open_welcome();
            d.draw();
            if by_mouse {
                d.click_on(way);
            } else {
                d.keys(&vec![KeyCode::Down; n]);
                d.key(KeyCode::Enter);
            }
            let there = match n {
                1 => matches!(d.app.overlay, Overlay::NewBook { .. }),
                2 => matches!(d.app.overlay, Overlay::Import(_)),
                3 => matches!(d.app.overlay, Overlay::Books { .. }),
                _ => matches!(d.app.overlay, Overlay::Deck(_)),
            };
            assert!(there, "{way}: {}", d.screen());
        }
    }
    d.app.overlay = Overlay::None;
    d.app.run_action(palette::Action::Welcome);
    assert!(at_door(&d), "Find anything brings it back");
}

/// Every theme has its world above the ways in, and none runs into them.
#[test]
fn every_world_fits_over_the_door() {
    let mut d = at_the_door("door-worlds", 120, 35);
    for t in crate::theme::presets() {
        d.app.theme = t.clone();
        for (w, h) in [(80, 24), (120, 35), (200, 60), (50, 20)] {
            d.resize(w, h);
            for frame in [0, 35, 400] {
                d.app.frame = frame;
                d.draw();
                let screen = d.screen().to_lowercase();
                assert!(!screen.contains("grimoire"), "{w}x{h}:\n{screen}");
                for words in WAYS.iter().chain(&["A quiet place"]) {
                    assert!(d.shows(words), "{} {w}x{h}:\n{}", t.name, d.screen());
                }
            }
        }
    }
}

#[test]
fn r2_box_whole_description() {
    if !shelf_home("welcome::r2_box_whole_description") {
        return;
    }
    let d = at_the_door("whole-description", 34, 35);
    assert!(d.shows("go."), "{}", d.screen());
}

/// The page can come back from the menu in the middle of a project.
#[test]
fn the_page_says_nothing_about_which_scene_is_open() {
    let d = at_the_door("whole-way", 120, 35);
    assert!(d.shows("itself as you go."), "{}", d.screen());
    assert!(!d.shows("first scene"), "{}", d.screen());
}
