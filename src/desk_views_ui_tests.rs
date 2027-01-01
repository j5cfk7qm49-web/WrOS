//! Help, the tutorial, Music, the pins and the second editor as views of the desk.
use ratatui::backend::TestBackend;

use super::*;
use crate::app::outline::DeskView;
use crate::app::pair::{Command, Mode};
use crate::palette::Action as A;
use crate::ui;

const COLS: u16 = 80;
const ROWS: u16 = 34;

/// Write with `view` beside it, and the keyboard in `view`.
fn beside_write(tag: &str, view: DeskView) -> Desk {
    let mut d = Desk::open(book(tag, true), 160, 40);
    d.app.pair.available = true;
    d.app.run_action(A::DeskPair(Command::OpenBeside(view)));
    assert!(d.app.on_the_desk(view), "{}", d.app.msg);
    d.app.switch_desk_view(view);
    assert_eq!(d.app.desk_view, view, "{}", d.app.msg);
    d
}

/// The view with the keyboard, as its tile shows it.
fn tile(d: &mut Desk) -> String {
    let mut term = ratatui::Terminal::new(TestBackend::new(COLS, ROWS)).unwrap();
    term.draw(|f| ui::draw_desk_tile(f, &mut d.app, None, None, true, false))
        .unwrap();
    let cells = &term.backend().buffer().content;
    cells.iter().map(ratatui::buffer::Cell::symbol).collect()
}

/// A key as the desk gives it: the tile is drawn, not the whole screen.
fn key(d: &mut Desk, code: KeyCode) {
    let mut armed = false;
    on_key(
        &mut d.app,
        KeyEvent::new(code, KeyModifiers::NONE),
        &mut armed,
    );
}

#[test]
fn help_stays_beside_the_page_and_f1_goes_to_it() {
    let mut d = beside_write("rc37-view-help", DeskView::Help);
    assert_eq!(d.app.overlay, Overlay::None);
    let shown = tile(&mut d);
    assert!(
        shown.contains("HELP") && shown.contains("search"),
        "{shown}"
    );
    for c in "sprint".chars() {
        key(&mut d, KeyCode::Char(c));
    }
    assert!(tile(&mut d).contains("sprint"));

    // Write has the keyboard, and the search is still there.
    d.app.switch_desk_view(DeskView::Write);
    d.app.switch_desk_view(DeskView::Help);
    assert!(tile(&mut d).contains("sprint"));

    d.app.switch_desk_view(DeskView::Write);
    key(&mut d, KeyCode::F(1));
    assert_eq!(d.app.desk_view, DeskView::Help);
    assert_eq!(d.app.overlay, Overlay::None);
    d.app.open_help(Some("music"));
    assert!(tile(&mut d).contains("Music"));
}

#[test]
fn esc_closes_the_view_when_its_box_would_close() {
    for view in [
        DeskView::Help,
        DeskView::Tutorial,
        DeskView::Music,
        DeskView::Pins,
    ] {
        let mut d = beside_write(&format!("rc37-view-esc-{view:?}"), view);
        tile(&mut d);
        key(&mut d, KeyCode::Esc);
        assert!(!d.app.on_the_desk(view), "{view:?}");
        assert_eq!(d.app.desk_view, DeskView::Write, "{view:?}");
        assert_eq!(d.app.overlay, Overlay::None, "{view:?}");
    }
}

#[test]
fn a_lesson_is_read_in_the_tutorials_view_and_help_opens_over_it() {
    let mut d = beside_write("rc37-view-tutorial", DeskView::Tutorial);
    let list = tile(&mut d);
    key(&mut d, KeyCode::Enter);
    let lesson = tile(&mut d);
    assert_ne!(list, lesson);
    assert_eq!(d.app.overlay, Overlay::None);

    key(&mut d, KeyCode::Char('h'));
    assert!(matches!(d.app.overlay, Overlay::Help { .. }));
    // From the page to the topics, then away.
    key(&mut d, KeyCode::Esc);
    if d.app.overlay != Overlay::None {
        key(&mut d, KeyCode::Esc);
    }
    // The help had the lesson's box to go back to. The lesson is in its view.
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(tile(&mut d), lesson);

    key(&mut d, KeyCode::Esc);
    assert_eq!(tile(&mut d), list);
    assert!(d.app.on_the_desk(DeskView::Tutorial));
}

#[test]
fn a_click_or_the_wheel_in_a_view_never_closes_it() {
    let mut d = beside_write("rc37-view-pointer", DeskView::Help);
    let before = tile(&mut d);
    d.app.on_click(0, 0);
    d.app.on_scroll(COLS / 2, ROWS / 2, true);
    d.app.on_scroll(COLS / 2, ROWS / 2, false);
    assert!(d.app.on_the_desk(DeskView::Help));
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(tile(&mut d), before);
}

#[test]
fn a_paste_goes_into_the_views_search_and_nowhere_else() {
    let mut d = beside_write("rc37-view-paste", DeskView::Help);
    let words = d.app.editor.text();
    d.app.paste_desk("corkboard");
    assert!(tile(&mut d).contains("corkboard"));
    assert_eq!(d.app.editor.text(), words);
    d.app.switch_desk_view(DeskView::Write);
    d.app.pair_command(Command::OpenBeside(DeskView::Tutorial));
    d.app.switch_desk_view(DeskView::Tutorial);
    d.app.paste_desk("d");
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(d.app.editor.text(), words);
}

#[test]
fn a_view_with_no_tile_of_its_own_gets_one_while_it_shows() {
    let mut d = beside_write("rc37-view-tiles", DeskView::Music);
    d.app.switch_desk_view(DeskView::Write);
    d.app.bars_apart = true;
    let mut top = ratatui::Terminal::new(TestBackend::new(120, 1)).unwrap();
    top.draw(|f| ui::draw_top_bar(f, &d.app)).unwrap();
    let hit = |d: &Desk, view| {
        let hits = d.app.bar_hits.borrow();
        hits.iter()
            .any(|(_, hit)| *hit == crate::app::overlays::BarHit::Tile(view))
    };
    assert!(hit(&d, DeskView::Music));
    assert!(!hit(&d, DeskView::Help));
}

#[test]
fn the_second_editor_has_a_tile_on_the_desk() {
    let (mut d, note) = secondary_book("rc37-second-tile", 160, 40, false);
    d.app.pair.available = true;
    choose_secondary(&mut d, &note);
    assert_eq!(d.app.desk_view, DeskView::Second, "{}", d.app.msg);
    assert_eq!(d.app.pair.mode, Mode::Pair);
    let second = d.app.editor.text();
    assert!(tile(&mut d).contains("Secondary"));

    // It isn't in Write as well.
    d.app.switch_desk_view(DeskView::Write);
    assert_eq!(d.app.focus, Focus::Editor);
    assert_ne!(d.app.editor.text(), second);
    assert!(!tile(&mut d).contains("Secondary"));

    // Typing goes to the one with the keyboard.
    let first = d.app.editor.text();
    d.app.switch_desk_view(DeskView::Second);
    tile(&mut d);
    key(&mut d, KeyCode::Char('x'));
    assert_ne!(d.app.editor.text(), second);
    d.app.switch_desk_view(DeskView::Write);
    assert_eq!(d.app.editor.text(), first);

    // Tab goes back to Write, and F11 closes the view and keeps the words.
    d.app.switch_desk_view(DeskView::Second);
    key(&mut d, KeyCode::Tab);
    assert_eq!(d.app.desk_view, DeskView::Write);
    key(&mut d, KeyCode::F(11));
    assert_eq!(d.app.desk_view, DeskView::Second);
    let typed = d.app.editor.text();
    key(&mut d, KeyCode::F(11));
    assert_eq!(d.app.desk_view, DeskView::Write);
    assert!(!d.app.second_apart() && !d.app.views.secondary_visible);
    key(&mut d, KeyCode::F(11));
    assert_eq!(d.app.editor.text(), typed);
}

/// A pin of what's open in the second editor: Enter goes there, as it says.
#[test]
fn a_pin_of_the_second_editors_document_goes_to_its_view() {
    let (mut d, note) = secondary_book("rc37-second-pin", 160, 40, false);
    d.app.pair.available = true;
    choose_secondary(&mut d, &note);
    assert_eq!(d.app.desk_view, DeskView::Second, "{}", d.app.msg);
    let second = d.app.editor.text();
    pin_document(&mut d, &note);
    d.app.overlay = Overlay::None;
    d.app
        .run_action(A::DeskPair(Command::OpenBeside(DeskView::Pins)));
    d.app.switch_desk_view(DeskView::Pins);
    assert_eq!(d.app.desk_view, DeskView::Pins, "{}", d.app.msg);
    tile(&mut d);
    key(&mut d, KeyCode::Enter);
    assert_eq!(d.app.desk_view, DeskView::Second, "{}", d.app.msg);
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.editor.text(), second);
}

#[test]
fn the_text_console_keeps_the_second_editor_inside_write() {
    let (mut d, note) = secondary_book("rc37-second-console", 160, 40, false);
    choose_secondary(&mut d, &note);
    assert_eq!(d.app.desk_view, DeskView::Write);
    assert!(!d.app.second_apart());
    assert_eq!(d.app.focus, Focus::Secondary);
}

fn desk_key(d: &mut Desk, digit: char, more: KeyModifiers) {
    let mut armed = false;
    let held = KeyModifiers::SUPER | KeyModifiers::CONTROL | more;
    on_key(
        &mut d.app,
        KeyEvent::new(KeyCode::Char(digit), held),
        &mut armed,
    );
}

/// The desks on the bar, and where to click them.
fn desks_on_the_bar(d: &mut Desk) -> Vec<(usize, u16)> {
    use crate::app::overlays::BarHit;
    let mut term = ratatui::Terminal::new(TestBackend::new(160, 1)).unwrap();
    term.draw(|f| ui::draw_top_bar(f, &d.app)).unwrap();
    let hits = d.app.bar_hits.borrow();
    let desk = |(at, hit): &(ratatui::layout::Rect, BarHit)| match hit {
        BarHit::Desk(n) => Some((*n, at.x)),
        _ => None,
    };
    hits.iter().filter_map(desk).collect()
}

#[test]
fn a_view_goes_to_a_desk_of_its_own_and_the_bar_says_which() {
    let mut d = beside_write("rc37-desks", DeskView::Help);
    assert!(desks_on_the_bar(&mut d).is_empty());
    desk_key(&mut d, '3', KeyModifiers::NONE);
    assert!(d.app.msg.contains("Desk 3 is empty"), "{}", d.app.msg);
    assert_eq!(d.app.desk_view, DeskView::Help);

    for c in "sprint".chars() {
        key(&mut d, KeyCode::Char(c));
    }
    desk_key(&mut d, '2', KeyModifiers::SHIFT);
    assert_eq!((d.app.pair.desk(), d.app.desk_view), (1, DeskView::Help));
    let bar = desks_on_the_bar(&mut d);
    assert_eq!(bar.iter().map(|(n, _)| *n).collect::<Vec<_>>(), [0, 1]);
    assert!(d.app.bar_click(bar[0].1, 0));
    assert_eq!((d.app.pair.desk(), d.app.desk_view), (0, DeskView::Write));

    // Help kept its search, and F1 finds it over there.
    key(&mut d, KeyCode::F(1));
    assert_eq!((d.app.pair.desk(), d.app.desk_view), (1, DeskView::Help));
    desk_key(&mut d, '1', KeyModifiers::NONE);
    desk_key(&mut d, '2', KeyModifiers::NONE);
    assert_eq!(d.app.desk_view, DeskView::Help);
}

#[test]
fn an_open_box_keeps_the_desk_in_front() {
    let mut d = beside_write("rc37-desks-modal", DeskView::Help);
    desk_key(&mut d, '2', KeyModifiers::SHIFT);
    d.app.open_kept();
    desk_key(&mut d, '1', KeyModifiers::NONE);
    assert_eq!(d.app.pair.desk(), 1);
    assert!(matches!(d.app.overlay, Overlay::Kept { .. }));
}
