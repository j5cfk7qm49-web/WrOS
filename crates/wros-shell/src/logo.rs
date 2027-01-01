//! The WrOS logo, the owner's design (2026-11-07): W, r, O and S in four boxes,
//! drawn with the very characters the owner typed. They are plain ASCII, so every
//! console font has them and the logo looks the same on the console before the
//! disk is unlocked as in a terminal later. The letters take the theme's accent
//! and the box its border. Where the full logo doesn't fit, a half-size copy does.
#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use crate::grimoire_theme::Theme;
use crate::to_u16;
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    widgets::Widget,
};

/// The logo as the owner typed it: `+ - |` are the boxes, `#` the letters.
pub const SKETCH: [&str; 17] = [
    "+----------------+----------------+",
    "| ###        ### |                |",
    "|  ##        ##  |                |",
    "|  ##   ##   ##  |  ###  #####    |",
    "|  ##  ####  ##  |   ## ###  ##   |",
    "|  ## ##  ## ##  |   ####         |",
    "|  ####    ####  |   ##           |",
    "| ###        ### |  ######        |",
    "+----------------+----------------+",
    "|     ######     |   ##########   |",
    "|   ###    ###   |  ##        ##  |",
    "|  ##        ##  |  ##            |",
    "|  ##        ##  |   ########     |",
    "|  ##        ##  |          ###   |",
    "|   ###    ###   |  ##       ##   |",
    "|     ######     |   #########    |",
    "+----------------+----------------+",
];

/// Columns and rows of the full logo.
pub const FULL: (u16, u16) = (35, 17);

/// The half-size logo: every two columns and two rows of the sketch become one,
/// a `#` wherever either had one.
pub fn compact() -> Vec<String> {
    let grid: Vec<Vec<char>> = SKETCH.iter().map(|row| row.chars().collect()).collect();
    let bars: Vec<usize> = (0..grid[0].len()).filter(|&c| grid[0][c] == '+').collect();
    let borders: Vec<usize> = (0..grid.len()).filter(|&r| grid[r][0] == '+').collect();
    let mut out = Vec::new();
    for (i, &border) in borders.iter().enumerate() {
        let mut line = String::new();
        for (j, &bar) in bars.iter().enumerate() {
            line.push('+');
            if let Some(&next) = bars.get(j + 1) {
                line.push_str(&"-".repeat((next - bar - 1) / 2));
            }
        }
        out.push(line);
        let Some(&next_border) = borders.get(i + 1) else {
            break;
        };
        let rows: Vec<usize> = (border + 1..next_border).collect();
        for pair in rows.chunks(2) {
            let mut line = String::from("|");
            for window in bars.windows(2) {
                for k in 0..(window[1] - window[0] - 1) / 2 {
                    let cols = [window[0] + 1 + 2 * k, window[0] + 2 + 2 * k];
                    let hash = pair
                        .iter()
                        .any(|&r| cols.iter().any(|&c| grid[r].get(c) == Some(&'#')));
                    line.push(if hash { '#' } else { ' ' });
                }
                line.push('|');
            }
            out.push(line);
        }
    }
    out
}

/// The logo, as large as fits, centred in its area.
pub struct Logo<'a> {
    pub theme: &'a Theme,
}

impl Logo<'_> {
    /// The rows the logo will take in an area this size.
    pub fn height_for(area: Rect) -> u16 {
        let compact = compact();
        let compact_height = to_u16(compact.len());
        if area.width >= FULL.0 && area.height >= FULL.1 {
            FULL.1
        } else if area.width >= to_u16(compact[0].chars().count()) && area.height >= compact_height
        {
            compact_height
        } else {
            1
        }
    }

    /// The columns the logo will take in an area this size, so things drawn under it (the start
    /// screen's progress bar) can be exactly as wide and share its centre.
    pub fn width_for(area: Rect) -> u16 {
        match Self::height_for(area) {
            h if h == FULL.1 => FULL.0,
            1 => to_u16("WrOS".len()),
            _ => to_u16(compact()[0].chars().count()),
        }
    }
}

/// The private-use view tile glyphs (`wros_graphics::unifont::TILES`), two cells each,
/// in W, r, O, S order: a square outline around each letter in the cell's foreground colour.
pub const TILE_GLYPHS: [[char; 2]; 4] = [
    ['\u{E120}', '\u{E121}'],
    ['\u{E122}', '\u{E123}'],
    ['\u{E124}', '\u{E125}'],
    ['\u{E126}', '\u{E127}'],
];

/// One cell of a large tile (`wros_graphics::unifont::LARGE_TILES`), W, r, O, S being 0 to 3. The
/// last of its four rows is the bar.
pub fn large_tile(tile: u16, column: u16, row: u16) -> char {
    char::from_u32(0xE200 + u32::from(tile * 24 + row * 6 + column)).unwrap_or(' ')
}

/// The horizontal bar drawn under each small tile in [`TileLogo`].
pub const TILE_BAR: char = '━';

/// The sign-in tile row (#193): four coloured outline tiles (W, r, O, S: `tile_colours`) in one
/// row, each with its bar below it, large where that fits. The inside of each tile stays the panel
/// background (no solid fill); the first `done` bars take their tile's colour.
pub struct TileLogo<'a> {
    pub theme: &'a Theme,
    pub colours: [Color; 4],
    pub done: usize,
}

impl TileLogo<'_> {
    /// Four two-cell tiles separated by single-cell spaces.
    pub const WIDTH: u16 = 11;
    /// One row of outline tiles and one row of bars below them.
    pub const HEIGHT: u16 = 2;
    /// Columns and rows of the large one.
    pub const LARGE: (u16, u16) = (24, 4);

    fn bar(&self, tile: usize) -> Color {
        if tile < self.done {
            self.colours[tile]
        } else {
            self.theme.border
        }
    }
}

impl Widget for TileLogo<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let (width, height) = Self::LARGE;
        if area.width >= width && area.height >= height {
            let left = area.x + (area.width - width) / 2;
            let top = area.y + (area.height - height) / 2;
            for (tile, x) in (0..4).zip((left..).step_by(6)) {
                for (column, row) in (0..6).flat_map(|column| (0..4).map(move |row| (column, row)))
                {
                    let i = usize::from(tile);
                    let colour = if row == 3 {
                        self.bar(i)
                    } else {
                        self.colours[i]
                    };
                    buf[(x + column, top + row)]
                        .set_char(large_tile(tile, column, row))
                        .set_style(Style::default().fg(colour));
                }
            }
            return;
        }
        let height = area.height.min(Self::HEIGHT);
        let top = area.y + (area.height - height) / 2;
        if area.width >= Self::WIDTH {
            let left = area.x + (area.width - Self::WIDTH) / 2;
            for (i, pair) in TILE_GLYPHS.into_iter().enumerate() {
                let x = left + to_u16(i * 3);
                let tile_style = Style::default().fg(self.colours[i]);
                buf[(x, top)].set_char(pair[0]).set_style(tile_style);
                buf[(x + 1, top)].set_char(pair[1]).set_style(tile_style);
                if height >= 2 {
                    let bar_style = Style::default().fg(self.bar(i));
                    buf[(x, top + 1)].set_char(TILE_BAR).set_style(bar_style);
                    buf[(x + 1, top + 1)]
                        .set_char(TILE_BAR)
                        .set_style(bar_style);
                }
            }
            return;
        }
        // Too narrow for the 11-cell tile row: the four letters, each in its colour.
        const LETTERS: [char; 4] = ['W', 'r', 'O', 'S'];
        let width = area.width.min(4);
        let left = area.x + (area.width - width) / 2;
        for (i, ch) in LETTERS.into_iter().enumerate().take(usize::from(width)) {
            let x = left + to_u16(i);
            buf[(x, top)]
                .set_char(ch)
                .set_style(Style::default().fg(self.colours[i]));
            if height >= 2 {
                buf[(x, top + 1)]
                    .set_char(TILE_BAR)
                    .set_style(Style::default().fg(self.bar(i)));
            }
        }
    }
}

impl Widget for Logo<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let lines: Vec<String> = match Self::height_for(area) {
            h if h == FULL.1 => SKETCH.iter().map(|l| l.to_string()).collect(),
            1 => vec!["WrOS".to_string()],
            _ => compact(),
        };
        let width = to_u16(lines.iter().map(|l| l.chars().count()).max().unwrap_or(0));
        let left = area.x + area.width.saturating_sub(width) / 2;
        let top = area.y + area.height.saturating_sub(to_u16(lines.len())) / 2;
        for (dy, line) in lines.iter().enumerate() {
            for (dx, ch) in line.chars().enumerate() {
                let (x, y) = (left + to_u16(dx), top + to_u16(dy));
                if ch == ' ' || x >= area.right() || y >= area.bottom() {
                    continue;
                }
                let colour: Color = match ch {
                    '+' | '-' | '|' => self.theme.border,
                    _ => self.theme.accent,
                };
                buf[(x, y)]
                    .set_char(ch)
                    .set_style(Style::default().fg(colour));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grimoire_theme::default_theme;

    fn drawn_at(width: u16, height: u16) -> (Buffer, Theme) {
        let theme = default_theme();
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        Logo { theme: &theme }.render(area, &mut buf);
        (buf, theme)
    }

    fn rows(buf: &Buffer) -> Vec<String> {
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn the_full_logo_is_the_owners_sketch_exactly() {
        let (buf, theme) = drawn_at(35, 17);
        assert_eq!(rows(&buf), SKETCH.map(str::to_string));
        assert_eq!(buf[(2, 1)].fg, theme.accent, "a letter takes the accent");
        assert_eq!(
            buf[(0, 0)].fg,
            theme.border,
            "the box takes the border colour"
        );
    }

    #[test]
    fn the_compact_logo_keeps_every_letter_at_half_size() {
        let small = compact();
        assert_eq!(small.len(), 11, "{small:#?}");
        assert!(small.iter().all(|l| l.chars().count() == 19), "{small:#?}");
        assert_eq!(small[0], "+--------+--------+");
        assert_eq!(small[5], "+--------+--------+");
        assert_eq!(small[10], "+--------+--------+");
        for band in [&small[1..5], &small[6..10]] {
            for half in [1..9, 10..18] {
                assert!(
                    band.iter().any(|l| l
                        .chars()
                        .skip(half.start)
                        .take(half.len())
                        .any(|c| c == '#')),
                    "{small:#?}"
                );
            }
        }
    }

    #[test]
    fn the_logo_shrinks_to_fit_and_never_draws_outside() {
        let (buf, _) = drawn_at(80, 14);
        assert!(rows(&buf).iter().any(|r| r.contains("+--------+--------+")));
        let (buf, _) = drawn_at(10, 3);
        assert!(rows(&buf).iter().any(|r| r.contains("WrOS")));
    }

    #[test]
    fn the_tile_logo_draws_outline_tiles_with_bars_and_no_solid_fill() {
        let theme = default_theme();
        let colours = [
            Color::Rgb(1, 1, 1),
            Color::Rgb(2, 2, 2),
            Color::Rgb(3, 3, 3),
            Color::Rgb(4, 4, 4),
        ];
        // Sizes the greeter draws for the sign-in header (beside the clock and standalone).
        for (width, height) in [
            (TileLogo::WIDTH, 17),
            (TileLogo::WIDTH, 11),
            (TileLogo::WIDTH, 9),
            (TileLogo::WIDTH, TileLogo::HEIGHT),
            (80, 2),
            (23, 17),
        ] {
            let area = Rect::new(0, 0, width, height);
            let mut buf = Buffer::empty(area);
            TileLogo {
                theme: &theme,
                colours,
                done: 4,
            }
            .render(area, &mut buf);
            let left = (width - TileLogo::WIDTH) / 2;
            let top = (height - TileLogo::HEIGHT) / 2;
            for (tile, pair) in TILE_GLYPHS.into_iter().enumerate() {
                let x = left + to_u16(tile * 3);
                for (dx, ch) in pair.into_iter().enumerate() {
                    let cx = x + to_u16(dx);
                    assert_eq!(
                        buf[(cx, top)].symbol(),
                        ch.to_string(),
                        "tile {tile} at {width}x{height}"
                    );
                    assert_eq!(
                        buf[(cx, top)].fg,
                        colours[tile],
                        "tile {tile} colour at {width}x{height}"
                    );
                    assert_eq!(
                        buf[(cx, top)].bg,
                        Color::Reset,
                        "tile {tile} must not have a solid fill at {width}x{height}"
                    );
                    assert_eq!(
                        buf[(cx, top + 1)].symbol(),
                        TILE_BAR.to_string(),
                        "bar {tile} at {width}x{height}"
                    );
                    assert_eq!(
                        buf[(cx, top + 1)].fg,
                        colours[tile],
                        "bar {tile} colour at {width}x{height}"
                    );
                    assert_eq!(
                        buf[(cx, top + 1)].bg,
                        Color::Reset,
                        "bar {tile} must not have a solid fill at {width}x{height}"
                    );
                }
                if tile < 3 {
                    assert_eq!(buf[(x + 2, top)].symbol(), " ");
                    assert_eq!(buf[(x + 2, top + 1)].symbol(), " ");
                }
            }
            assert!(
                buf.content.iter().all(|c| c.bg == Color::Reset),
                "no cell gets a solid background fill at {width}x{height}"
            );
        }

        // Partial progress dims only the remaining bars; tiles stay outlined in their colours.
        let area = Rect::new(0, 0, TileLogo::WIDTH, TileLogo::HEIGHT);
        let mut buf = Buffer::empty(area);
        TileLogo {
            theme: &theme,
            colours,
            done: 2,
        }
        .render(area, &mut buf);
        assert_eq!(buf[(0, 1)].fg, colours[0]);
        assert_eq!(buf[(3, 1)].fg, colours[1]);
        assert_eq!(buf[(6, 1)].fg, theme.border);
        assert_eq!(buf[(9, 1)].fg, theme.border);

        // Narrow fallback keeps the four coloured letters and bars without filling their ground.
        let small = Rect::new(0, 0, 10, 3);
        let mut buf = Buffer::empty(small);
        TileLogo {
            theme: &theme,
            colours,
            done: 4,
        }
        .render(small, &mut buf);
        let row: String = (0..10).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(row.contains("WrOS"), "{row:?}");
        let w = (0..10).find(|&x| buf[(x, 0)].symbol() == "W").unwrap();
        for (i, colour) in colours.into_iter().enumerate() {
            assert_eq!(buf[(w + to_u16(i), 0)].fg, colour);
            assert_eq!(buf[(w + to_u16(i), 0)].bg, Color::Reset);
            assert_eq!(buf[(w + to_u16(i), 1)].symbol(), TILE_BAR.to_string());
            assert_eq!(buf[(w + to_u16(i), 1)].fg, colour);
        }
    }

    #[test]
    fn the_tile_logo_is_large_where_that_fits() {
        let theme = default_theme();
        let colours = [1, 2, 3, 4].map(|n| Color::Rgb(n, n, n));
        for (width, height) in [(24, 4), (80, 10), (170, 17)] {
            let area = Rect::new(0, 0, width, height);
            let mut buf = Buffer::empty(area);
            TileLogo {
                theme: &theme,
                colours,
                done: 3,
            }
            .render(area, &mut buf);
            let (left, top) = ((width - 24) / 2, (height - 4) / 2);
            for tile in 0..4 {
                for row in 0..4 {
                    for column in 0..6 {
                        let cell = &buf[(left + tile * 6 + column, top + row)];
                        assert_eq!(cell.symbol(), large_tile(tile, column, row).to_string());
                        let unlit_bar = row == 3 && tile == 3;
                        let colour = if unlit_bar {
                            theme.border
                        } else {
                            colours[usize::from(tile)]
                        };
                        assert_eq!((cell.fg, cell.bg), (colour, Color::Reset));
                    }
                }
            }
            let drawn = buf
                .content
                .iter()
                .filter(|cell| cell.symbol() != " ")
                .count();
            assert_eq!(drawn, 24 * 4, "nothing else at {width}x{height}");
        }
    }

    #[test]
    fn console_colours_are_named_ansi_colours_and_the_saved_theme_stays_rgb() {
        use crate::grimoire_theme::{ROLES, presets, to_config};
        for original in presets() {
            let saved = to_config(&original);
            let console = original.for_console();
            for i in 0..ROLES.len() {
                assert!(!matches!(
                    console.role(i),
                    Color::Rgb(..) | Color::Indexed(_)
                ));
            }
            assert!(!matches!(console.accent, Color::Black | Color::Reset));
            assert!(!matches!(console.border, Color::Black | Color::Reset));
            assert!(!matches!(console.text, Color::Black | Color::Reset));
            assert_eq!(to_config(&original), saved);
            assert_eq!(console.for_console(), console);
        }
    }
}
