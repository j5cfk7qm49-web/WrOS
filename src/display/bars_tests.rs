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
