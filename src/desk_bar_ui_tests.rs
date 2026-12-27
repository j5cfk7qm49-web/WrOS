//! The bars, menus and boxes the desk draws on surfaces of their own.
use ratatui::backend::TestBackend;

use super::*;
use crate::app::outline::DeskView;
use crate::app::overlays::BarHit;
use crate::palette::{Action as A, Title};
use crate::ui;

const WIDE: u16 = 120;
const TALL: u16 = 40;
const TOP_ROWS: u16 = 1;
const BOTTOM_ROWS: u16 = 2;

/// Draw both bars as the desk does, and give their words.
fn bars(app: &mut App) -> (String, String) {
    let mut top = ratatui::Terminal::new(TestBackend::new(WIDE, TOP_ROWS)).unwrap();
    let mut bottom = ratatui::Terminal::new(TestBackend::new(WIDE, BOTTOM_ROWS)).unwrap();
    top.draw(|f| ui::draw_top_bar(f, app)).unwrap();
    bottom
        .draw(|f| ui::draw_bottom_bars(f, app, TALL - BOTTOM_ROWS))
        .unwrap();
    (words(&top), words(&bottom))
}

fn words(terminal: &ratatui::Terminal<TestBackend>) -> String {
    let cells = &terminal.backend().buffer().content;
    cells.iter().map(ratatui::buffer::Cell::symbol).collect()
}

fn over(app: &App) -> Option<ui::Over> {
    let mut canvas = ratatui::Terminal::new(TestBackend::new(WIDE, TALL)).unwrap();
    let mut drawn = None;
    canvas.draw(|f| drawn = ui::draw_over(f, app)).unwrap();
    drawn
}

/// One view between the bars.
fn view(app: &mut App, width: u16) -> String {
    let size = TestBackend::new(width, TALL - TOP_ROWS - BOTTOM_ROWS);
    let mut terminal = ratatui::Terminal::new(size).unwrap();
    terminal
        .draw(|f| ui::draw_desk_tile(f, app, None, None, true, false))
        .unwrap();
    words(&terminal)
}

fn title(app: &App, title: Title) -> (u16, u16) {
    let hits = app.bar_hits.borrow();
    let found = hits.iter().find(|(_, hit)| *hit == BarHit::Title(title));
    let (at, _) = found.unwrap();
    (at.x + 1, at.y)
}

#[test]
fn the_views_draw_no_bars_when_the_desk_does() {
    let mut d = Desk::open(book("rc37-bars-apart", true), WIDE, TALL);
    assert!(view(&mut d.app, WIDE).contains("Project"));
    d.app.bars_apart = true;
    let (top, bottom) = bars(&mut d.app);
    let hits = d.app.bar_hits.borrow().clone();
    let widgets = d.app.widget_hits.clone();
    assert!(top.contains("Project"));
    assert!(!bottom.trim().is_empty());

    let drawn = view(&mut d.app, WIDE / 2);
    assert!(!drawn.contains("Project"), "{drawn}");
    assert_eq!(
        *d.app.bar_hits.borrow(),
        hits,
        "a view leaves the hits alone"
    );
    assert_eq!(d.app.widget_hits, widgets);
    assert!(
        widgets.iter().all(|(at, _)| at.y >= TALL - BOTTOM_ROWS),
        "the bottom bars are hit where they are on the screen"
    );
}

#[test]
fn a_menu_opens_over_the_desk_and_not_in_a_view() {
    let mut d = Desk::open(book("rc37-menu-over", true), WIDE, TALL);
    d.app.bars_apart = true;
    bars(&mut d.app);
    assert!(over(&d.app).is_none(), "nothing is open");
    let before = view(&mut d.app, 50);

    let at = title(&d.app, Title::View);
    d.app.desk_click(at.0, at.1);
    bars(&mut d.app);
    let menu = over(&d.app).unwrap();
    assert_eq!(menu.at.y, TOP_ROWS, "right under its title");
    assert!(menu.at.width < WIDE && menu.at.bottom() <= TALL - BOTTOM_ROWS);
    assert_eq!(
        menu.cells.len(),
        usize::from(menu.at.width * menu.at.height)
    );
    assert_eq!(view(&mut d.app, 50), before, "the page stays as it was");

    // Its rows are where they are on the screen.
    let row = {
        let hits = d.app.bar_hits.borrow();
        let row = hits.iter().find(|(_, hit)| *hit == BarHit::Row(2)).unwrap();
        (row.0.x + 1, row.0.y)
    };
    assert!(menu.at.contains(row.into()));
    d.app.bar_hover(row.0, row.1);
    assert!(matches!(d.app.overlay, Overlay::Bar { sel: 2, .. }));

    d.app.close_menu();
    assert_eq!(d.app.overlay, Overlay::None);
}

/// Beside a side list the page shows through. Its cells are left out.
#[test]
fn the_empty_corner_beside_a_side_list_is_see_through() {
    let mut d = Desk::open(book("rc37-menu-side", true), WIDE, TALL);
    d.app.bars_apart = true;
    d.app.open_bar(Some(Title::Tools), true);
    bars(&mut d.app);
    let alone = over(&d.app).unwrap();
    assert!(alone.cells.iter().all(Option::is_some), "a menu is solid");

    let rows = d.app.bar_rows(Title::Tools);
    let group = rows.iter().position(|row| matches!(row.action, A::Side(_)));
    for _ in 0..group.unwrap() {
        d.key(KeyCode::Down);
    }
    d.key(KeyCode::Right);
    bars(&mut d.app);
    let both = over(&d.app).unwrap();
    assert!(both.at.width > alone.at.width);
    assert!(both.cells.iter().any(Option::is_none));
}

#[test]
fn a_click_in_a_view_never_lands_on_a_bar() {
    let mut d = Desk::open(book("rc37-bar-clicks", true), WIDE, TALL);
    d.app.bars_apart = true;
    bars(&mut d.app);
    view(&mut d.app, WIDE);
    let at = title(&d.app, Title::View);
    // The same place in a view is its own first line.
    d.app.on_click(at.0, at.1);
    assert_eq!(d.app.overlay, Overlay::None);
    d.app.desk_click(at.0, at.1);
    assert!(d.app.overlay.is_menu());
}

#[test]
fn the_bar_marks_every_view_on_the_screen() {
    if !shelf_home("desk_bar_ui_tests::the_bar_marks_every_view_on_the_screen") {
        return;
    }
    let mut d = Desk::open(book("rc37-bar-open-views", true), WIDE, TALL);
    assert_eq!(d.app.pair.shown(DeskView::Write), [DeskView::Write]);
    d.app.pair.available = true;
    d.app.pair.command(
        crate::app::layout::Command::PairWith(DeskView::Read),
        DeskView::Write,
    );
    let mut shown = d.app.pair.shown(DeskView::Write);
    shown.sort_by_key(|view| *view as u8);
    let mut wanted = [DeskView::Write, DeskView::Read];
    wanted.sort_by_key(|view| *view as u8);
    assert_eq!(shown, wanted);
    d.app.linux_console = true;
    d.app.tile_glyphs = false;
    let mut top = ratatui::Terminal::new(TestBackend::new(WIDE, TOP_ROWS)).unwrap();
    top.draw(|f| ui::draw_top_bar(f, &mut d.app)).unwrap();
    let hits = d.app.bar_hits.borrow();
    let tile = |v| {
        let (at, _) = hits
            .iter()
            .find(|(_, hit)| *hit == BarHit::Tile(v))
            .unwrap();
        &top.backend().buffer()[(at.x, at.y)]
    };
    assert_ne!(tile(DeskView::Write).bg, tile(DeskView::Outline).bg);
    assert_ne!(tile(DeskView::Read).fg, tile(DeskView::Outline).fg);
}

/// #297: every waiting move is handled, and only a menu change draws in between.
#[test]
fn waiting_moves_over_the_desks_menu_are_drawn_once() {
    use std::collections::VecDeque;

    let mut d = Desk::open(book("rc37-bars-moves", true), WIDE, TALL);
    d.app.bars_apart = true;
    d.app.open_bar(Some(Title::View), true);
    bars(&mut d.app);
    over(&d.app);
    let row = |app: &App, i| {
        let hits = app.bar_hits.borrow();
        let row = hits.iter().find(|(_, hit)| *hit == BarHit::Row(i)).unwrap();
        (row.0.x + 1, row.0.y)
    };
    let rows: Vec<_> = (0..4).map(|i| row(&d.app, i)).collect();
    let view = title(&d.app, Title::View);
    d.app.open_bar(Some(Title::Book), true);
    bars(&mut d.app);
    over(&d.app);

    let mut moves: VecDeque<_> = [view].into();
    for _ in 0..10 {
        moves.extend(&rows);
    }
    let sent = moves.len();
    let (mut seen, mut draws) = (0, 0);
    while let Some(first) = moves.pop_front() {
        let last = crate::settle_moves(
            &mut moves,
            &mut d.app,
            first,
            |moves| !moves.is_empty(),
            VecDeque::pop_front,
            |_, app, at| {
                seen += 1;
                app.bar_hover(at.0, at.1);
            },
        );
        if let Some(at) = last {
            seen += 1;
            d.app.bar_hover(at.0, at.1);
        }
        bars(&mut d.app);
        over(&d.app);
        draws += 1;
    }
    assert_eq!((seen, draws), (sent, 2));
    assert!(matches!(
        d.app.overlay,
        Overlay::Bar {
            title: Title::View,
            sel: 3,
            ..
        }
    ));
}

/// Write and read in one tile: the keys go from tabs to a stack and back.
#[test]
fn views_in_one_tile_have_their_names_at_the_top() {
    let brain = tempfile::tempdir().unwrap();
    let mut d = Desk::open(book("rc37-strip", true), WIDE, TALL);
    let at = |name| brain.path().join(name);
    d.app.commonplace.set_paths(at("Commonplace"), at("cache"));
    d.app.pair.available = true;
    d.app.bars_apart = true;
    d.app
        .pair_command(crate::app::layout::Command::OpenBeside(DeskView::Outline));
    let next = KeyEvent::new(
        KeyCode::Char('t'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    d.press(next);
    let drawn = view(&mut d.app, WIDE);
    let first: String = drawn.chars().take(usize::from(WIDE)).collect();
    assert!(first.starts_with(" Write  Outline "), "{first}");
    assert_eq!(d.app.strip_hits.len(), 2);

    // A click on a name shows that view, and the keys go to it.
    let (at, _) = d.app.strip_hits[1];
    d.app.on_click(at.x + 1, at.y);
    assert_eq!(d.app.desk_view, DeskView::Outline);
    view(&mut d.app, WIDE);
    assert_eq!(d.app.strip_hits.len(), 2);

    // One name on each line.
    d.press(next);
    view(&mut d.app, WIDE);
    let rows: Vec<u16> = d.app.strip_hits.iter().map(|(at, _)| at.y).collect();
    assert_eq!(rows, [0, 1]);

    // And side by side again, with no names.
    d.press(next);
    view(&mut d.app, WIDE);
    assert!(d.app.strip_hits.is_empty());
    assert_eq!(d.app.pair.saved.as_ref().unwrap().views().len(), 2);
}

/// The quiet grey all but vanished on the bar's ground, and with it the views behind.
#[test]
fn the_names_of_the_views_behind_can_be_read_in_every_theme() {
    use crate::theme::{contrast, presets};
    let mut d = Desk::open(book("rc37-strip-colours", true), WIDE, TALL);
    d.app.pair.available = true;
    d.app
        .pair_command(crate::app::layout::Command::OpenBeside(DeskView::Outline));
    d.app.pair_command(crate::app::layout::Command::NextShow);
    for theme in presets() {
        let mut terminal = ratatui::Terminal::new(TestBackend::new(WIDE, TALL)).unwrap();
        let name = theme.name.clone();
        d.app.theme = theme;
        terminal
            .draw(|f| ui::draw_desk_tile(f, &mut d.app, None, None, true, false))
            .unwrap();
        assert_eq!(d.app.strip_hits.len(), 2, "{name}");
        for (at, view) in &d.app.strip_hits {
            let cell = &terminal.backend().buffer()[(at.x + 1, at.y)];
            // Colours a terminal picks for itself can't be measured.
            if let Some(c) = contrast(cell.fg, cell.bg) {
                assert!(c >= ui::LEGIBLE, "{name}: {} is {c:.2} to 1", view.label());
            }
        }
    }
}

#[test]
fn focus_mode_hides_the_names_of_the_tabs() {
    let brain = tempfile::tempdir().unwrap();
    let mut d = Desk::open(book("rc37-strip-focus", true), WIDE, TALL);
    let at = |name| brain.path().join(name);
    d.app.commonplace.set_paths(at("Commonplace"), at("cache"));
    d.app.pair.available = true;
    d.app
        .pair_command(crate::app::layout::Command::OpenBeside(DeskView::Outline));
    d.app.pair_command(crate::app::layout::Command::NextShow);
    d.app.switch_desk_view(DeskView::Write);
    view(&mut d.app, WIDE);
    assert_eq!(d.app.strip_hits.len(), 2);
    d.app.toggle_focus_mode();
    view(&mut d.app, WIDE);
    assert!(d.app.strip_hits.is_empty());
}

#[test]
fn the_search_for_a_source_lies_over_the_desk() {
    let mut d = Desk::open(book("rc37-sources-over", true), WIDE, TALL);
    d.app.bars_apart = true;
    bars(&mut d.app);
    d.app.run_action(A::ProjectSources);
    assert!(matches!(d.app.overlay, Overlay::ProjectSources(_)));
    let page = view(&mut d.app, 60);
    let found = over(&d.app).expect("a box of its own");
    assert!(
        found.at.width > 60,
        "wider than the view it was asked for in"
    );
    d.app.overlay = Overlay::None;
    assert_eq!(view(&mut d.app, 60), page, "the view stays as it was");
}
