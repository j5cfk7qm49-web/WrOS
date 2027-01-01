use ratatui::layout::Rect;

use super::*;
use crate::app::layout::format_setup_key;

#[test]
fn a_setup_key_names_every_screen_again() {
    let outputs = [
        ("eDP-1".to_owned(), 1366, 768),
        ("HDMI-1".to_owned(), 1920, 1080),
    ];
    let read = places(&format_setup_key(&outputs));
    let read: Vec<_> = read
        .into_iter()
        .map(|place| (place.name, place.width, place.height))
        .collect();
    assert_eq!(read, [outputs[1].clone(), outputs[0].clone()]);
    assert!(places("default").is_empty());
}

#[test]
fn fallback_bars_stay_until_all_requested_bars_are_visible() {
    let (p, _wire) = Presenter::layer_presenter(&[10, 11], true).unwrap();
    let outputs = p.outputs();
    let presenter = Rc::new(RefCell::new(p));
    presenter
        .borrow_mut()
        .name_output_for_test(outputs[0].id, "a");
    let mut bars = Bars::default();
    let show = |screen: &Screen| {
        for bar in [&screen.top, &screen.bottom] {
            let id = state(bar).unwrap().id;
            presenter
                .borrow_mut()
                .window_mut(id)
                .unwrap()
                .presented_frames = 1;
        }
    };
    bars.sync(&presenter, "a:960x640", "a", false);
    assert!(!bars.ready());
    show(&bars.screens[0]);
    assert!(bars.ready());

    let both = "a:960x640+b:960x640";
    bars.sync(&presenter, both, "a", false);
    assert!(!bars.ready());
    presenter
        .borrow_mut()
        .name_output_for_test(outputs[1].id, "b");
    bars.sync(&presenter, both, "a", false);
    assert!(!bars.ready());
    bars.screens.iter().for_each(show);
    assert!(bars.ready());
}

#[test]
fn a_screen_too_short_for_the_bars_and_a_line_has_none() {
    let place = |width, height| Place {
        name: "a".into(),
        width,
        height,
    };
    assert_eq!(cells(&place(1366, 768)), Some((170, 48)));
    assert_eq!(cells(&place(1366, 64)), Some((170, 4)));
    assert_eq!(cells(&place(1366, 63)), None);
    assert_eq!(cells(&place(7, 768)), None);
}

/// 1080 pixels hold 67 lines and half of one. The half is above the bottom bars,
/// so a panel that stands on them has to come down with them.
#[test]
fn a_panel_at_the_bottom_stands_on_the_bars() {
    let menu = pixels(Rect::new(2, 1, 30, 10), (240, 67), 1080);
    assert_eq!(
        (menu.x, menu.y, menu.width, menu.height),
        (16, 16, 240, 160)
    );
    let panel = pixels(Rect::new(200, 55, 40, 10), (240, 67), 1080);
    assert_eq!(panel.y, 55 * 16 + 8);
    assert_eq!(panel.y + panel.height as i32, 1080 - 32);
}

pub(crate) fn exercise_popup(app: &mut App, case: u8) {
    let (p, _wire) = Presenter::layer_presenter(&[10, 11], true).unwrap();
    let output = p.outputs()[0].id;
    let presenter = Rc::new(RefCell::new(p));
    let screen = Screen::open(&presenter, output, ((120, 40), 640)).unwrap();
    for bar in [&screen.top, &screen.bottom] {
        let id = state(bar).unwrap().id;
        presenter
            .borrow_mut()
            .window_mut(id)
            .unwrap()
            .presented_frames = 1;
    }
    let mut bars = Bars {
        screens: vec![screen],
        covers_setup: true,
        front: Some(output),
        ..Default::default()
    };
    app.overlay = Overlay::Widget {
        kind: crate::gauges::Widget::Clock,
        sel: 0,
    };
    app.bars_apart = true;
    bars.draw(app, true, false);
    let window = state(&bars.over.as_ref().unwrap().terminal).unwrap().id;
    match case {
        1 => {
            bars.screens[0].height += 7;
            bars.draw(app, true, false);
            assert_ne!(
                window,
                state(&bars.over.as_ref().unwrap().terminal).unwrap().id
            );
        }
        2 => {
            app.bars_apart = false;
            bars.draw(app, false, true);
            assert!(bars.over.is_some());
        }
        4 => {
            bars.sync(&presenter, "a:960x48+b:960x48", "a", true);
            bars.draw(app, true, false);
            assert!(bars.over.is_none());
        }
        _ => {
            bars.leaving = bars.over.take();
            let event = WindowEvent::Key {
                window,
                keysym: 120,
                text: Some("x".into()),
                modifiers: Default::default(),
                pressed: true,
            };
            assert!(matches!(bars.input(app, &event), Some(Some(Event::Key(_)))));
        }
    }
}

/// The bars of two screens, as if all of them were on, with the keyboard on
/// the first. Also the window of the second one's top bar, and two big ones.
pub(crate) fn two_screens() -> (Bars, WindowId, [Terminal; 2], impl Sized) {
    let (p, wire) = Presenter::layer_presenter(&[10, 11], true).unwrap();
    let outputs = p.outputs();
    let presenter = Rc::new(RefCell::new(p));
    for (output, name) in outputs.iter().zip(["a", "b"]) {
        presenter.borrow_mut().name_output_for_test(output.id, name);
    }
    let mut bars = Bars::default();
    bars.sync(&presenter, "a:960x640+b:960x640", "a", false);
    for bar in bars.screens.iter().flat_map(|s| [&s.top, &s.bottom]) {
        let id = state(bar).unwrap().id;
        let mut presenter = presenter.borrow_mut();
        presenter.window_mut(id).unwrap().presented_frames = 1;
    }
    assert!(bars.ready());
    let views = [0, 1].map(|n| {
        let id = (presenter.borrow_mut())
            .open_bar(outputs[n].id, BarEdge::Top, 640)
            .unwrap();
        let size = wros_wayland::PixelSize {
            width: 960,
            height: 640,
        };
        let mut shown = presenter.borrow_mut();
        shown.window_mut(id).unwrap().resize(size);
        drop(shown);
        terminal(&presenter, id).unwrap()
    });
    let other = bars.screens.iter().find(|s| s.output == outputs[1].id);
    let top = state(&other.unwrap().top).unwrap().id;
    (bars, top, views, wire)
}

#[test]
fn r3_box_short_screen() {
    assert!(places("a:960x640+b:960x48").is_empty());
}
