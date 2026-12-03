#![cfg(feature = "writing-bar")]

use ratatui::{backend::Backend, buffer::Cell, style::Color};
use wros_graphics::{TextSize, clock};

const BACKGROUND: [u8; 3] = [18, 22, 26];

fn check_pixels(symbols: [&str; 2], fixture: &str, ink: impl Fn(u8) -> [u8; 3]) {
    let cells = symbols.map(|symbol| {
        let mut cell = Cell::default();
        cell.set_symbol(symbol);
        cell.set_fg(Color::Rgb(93, 190, 240)).set_bg(Color::Rgb(
            BACKGROUND[0],
            BACKGROUND[1],
            BACKGROUND[2],
        ));
        cell
    });
    let mut raster = TextSize::Writing.raster(2, 1);
    raster
        .draw([(0, 0, &cells[0]), (1, 0, &cells[1])].into_iter())
        .unwrap();
    assert_eq!(fixture.lines().count(), 16);
    for (y, row) in fixture.lines().enumerate() {
        assert_eq!(row.len(), 16);
        for (x, pixel) in row.bytes().enumerate() {
            assert_eq!(
                raster.rgb_pixmap.get_pixel(x, y),
                ink(pixel),
                "{x},{y} ({})",
                char::from(pixel)
            );
        }
    }
}

#[test]
fn the_level_icons_match_the_approved_pixels() {
    let fixtures = [
        (0, include_str!("bar-icons/wifi-off.txt")),
        (1, include_str!("bar-icons/wifi-connected-no-signal.txt")),
        (2, include_str!("bar-icons/wifi-1-of-4.txt")),
        (3, include_str!("bar-icons/wifi-2-of-4.txt")),
        (4, include_str!("bar-icons/wifi-3-of-4.txt")),
        (5, include_str!("bar-icons/wifi-4-of-4.txt")),
        (6, include_str!("bar-icons/battery-0.txt")),
        (6, include_str!("bar-icons/battery-5.txt")),
        (7, include_str!("bar-icons/battery-12.txt")),
        (10, include_str!("bar-icons/battery-40.txt")),
        (12, include_str!("bar-icons/battery-72.txt")),
        (15, include_str!("bar-icons/battery-100.txt")),
        (16, include_str!("bar-icons/battery-charging.txt")),
        (17, include_str!("bar-icons/sound-0-waves.txt")),
        (18, include_str!("bar-icons/sound-1-waves.txt")),
        (19, include_str!("bar-icons/sound-2-waves.txt")),
        (20, include_str!("bar-icons/sound-3-waves.txt")),
        (21, include_str!("bar-icons/sound-muted.txt")),
    ];
    for (slot, fixture) in fixtures {
        let left = 0xE140 + 2 * slot;
        let symbols = [left, left + 1].map(|cp| char::from_u32(cp).unwrap().to_string());
        check_pixels(symbols.each_ref().map(String::as_str), fixture, |pixel| {
            if pixel == b'#' {
                [93, 190, 240]
            } else {
                BACKGROUND
            }
        });
    }
}

#[test]
fn the_clock_raster_matches_every_role_in_the_approved_pixels() {
    let fixtures = [
        ((0, 0, 0), include_str!("bar-icons/clock-000000.txt")),
        ((7, 57, 3), include_str!("bar-icons/clock-075703.txt")),
        ((7, 58, 3), include_str!("bar-icons/clock-075803.txt")),
        ((9, 0, 12), include_str!("bar-icons/clock-090012.txt")),
        ((11, 55, 58), include_str!("bar-icons/clock-115558.txt")),
        ((12, 0, 59), include_str!("bar-icons/clock-120059.txt")),
        ((13, 10, 20), include_str!("bar-icons/clock-131020.txt")),
        ((22, 40, 47), include_str!("bar-icons/clock-224047.txt")),
    ];
    let sun = [255, 180, 0];
    let moon = [40, 100, 250];
    let sky = [255, 74, 58];
    for ((h, m, s), fixture) in fixtures {
        let (hours, seconds) = if h < 12 { (sun, moon) } else { (moon, sun) };
        for quarter in [[0xf2, 0xef, 0xe6], [0x14; 3]] {
            let symbols = clock::symbols(h, m, s, [hours, seconds, quarter, sky]);
            check_pixels(
                symbols.each_ref().map(String::as_str),
                fixture,
                |pixel| match pixel {
                    b'H' => hours,
                    b's' => seconds,
                    b'q' => quarter,
                    b'm' | b'c' => sky,
                    b'.' => BACKGROUND,
                    _ => panic!("unknown fixture pixel"),
                },
            );
        }
        let one_ink = [0; 3];
        let symbols = clock::symbols(h, m, s, [one_ink; 4]);
        check_pixels(symbols.each_ref().map(String::as_str), fixture, |pixel| {
            if pixel == b'.' { BACKGROUND } else { one_ink }
        });
    }
}

#[test]
fn all_minute_dot_positions_match_the_approved_dial() {
    for line in include_str!("bar-icons/minute-dot-positions.txt")
        .lines()
        .skip(1)
    {
        let mut fields = line
            .split(|ch: char| !ch.is_ascii_digit())
            .filter_map(|s| s.parse::<usize>().ok());
        let minute = u8::try_from(fields.nth(1).unwrap()).unwrap();
        let (x0, y0) = (fields.next().unwrap(), fields.next().unwrap());
        let dot = [255, 1, 2];
        let halves = clock::symbols(0, minute, 0, [[0; 3], [0; 3], [0; 3], dot]);
        for (side, symbol) in halves.iter().enumerate() {
            let cell = clock::ClockCell::decode(symbol).unwrap();
            for y in 0..16 {
                for x in 0..8 {
                    let global = side * 8 + x;
                    let expected = (global, y) == (7, 7)
                        || (x0..x0 + 2).contains(&global) && (y0..y0 + 2).contains(&y);
                    assert_eq!(
                        cell.pixel(x, y) == Some(dot),
                        expected,
                        "minute {minute}, {global},{y}"
                    );
                }
            }
        }
    }
}
