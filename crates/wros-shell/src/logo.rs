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

/// The logo as the start-up mark (#178): each box and its letter in that view tile's colour (W, r,
/// O, S: `tile_colours`), and the first `done` boxes filled, as the tiles fill while WrOS starts.
pub struct TileLogo<'a> {
    pub theme: &'a Theme,
    pub colours: [Color; 4],
    pub done: usize,
}

/// What a filled box's letters are drawn in: the start-up background.
pub const FILLED_INK: Color = Color::Rgb(18, 18, 22);

impl Widget for TileLogo<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let lines = Logo::lines(area);
        let (left, top) = Logo::origin(area, &lines);
        if lines.len() == 1 {
            // Too small for boxes: the four letters, each in its colour.
            for (i, ch) in lines[0].chars().enumerate() {
                let x = left + to_u16(i);
                if x < area.right() {
                    let style = if i < self.done {
                        Style::default().fg(FILLED_INK).bg(self.colours[i])
                    } else {
                        Style::default().fg(self.colours[i])
                    };
                    buf[(x, top)].set_char(ch).set_style(style);
                }
            }
            return;
        }
        // The middle bar and the middle border split the logo into its four boxes.
        let bars: Vec<usize> = lines[0]
            .chars()
            .enumerate()
            .filter(|&(_, c)| c == '+')
            .map(|(i, _)| i)
            .collect();
        let borders: Vec<usize> = (0..lines.len())
            .filter(|&r| lines[r].starts_with('+'))
            .collect();
        let middle_bar = bars.get(1).copied().unwrap_or(0);
        let middle_border = borders.get(1).copied().unwrap_or(0);
        for (dy, line) in lines.iter().enumerate() {
            for (dx, ch) in line.chars().enumerate() {
                let (x, y) = (left + to_u16(dx), top + to_u16(dy));
                if x >= area.right() || y >= area.bottom() {
                    continue;
                }
                if matches!(ch, '+' | '-' | '|') {
                    buf[(x, y)]
                        .set_char(ch)
                        .set_style(Style::default().fg(self.theme.border));
                    continue;
                }
                let tile = usize::from(dx > middle_bar) + 2 * usize::from(dy > middle_border);
                let style = if tile < self.done {
                    Style::default().fg(FILLED_INK).bg(self.colours[tile])
                } else if ch == ' ' {
                    continue;
                } else {
                    Style::default().fg(self.colours[tile])
                };
                buf[(x, y)].set_char(ch).set_style(style);
            }
        }
    }
}

impl Logo<'_> {
    fn lines(area: Rect) -> Vec<String> {
        match Self::height_for(area) {
            h if h == FULL.1 => SKETCH.iter().map(|l| l.to_string()).collect(),
            1 => vec!["WrOS".to_string()],
            _ => compact(),
        }
    }

    fn origin(area: Rect, lines: &[String]) -> (u16, u16) {
        let width = to_u16(lines.iter().map(|l| l.chars().count()).max().unwrap_or(0));
        (
            area.x + area.width.saturating_sub(width) / 2,
            area.y + area.height.saturating_sub(to_u16(lines.len())) / 2,
        )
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
    fn the_tile_logo_colours_each_box_and_fills_the_steps_done() {
        let theme = default_theme();
        let colours = [
            Color::Rgb(1, 1, 1),
            Color::Rgb(2, 2, 2),
            Color::Rgb(3, 3, 3),
            Color::Rgb(4, 4, 4),
        ];
        let area = Rect::new(0, 0, 35, 17);
        let mut buf = Buffer::empty(area);
        TileLogo {
            theme: &theme,
            colours,
            done: 3,
        }
        .render(area, &mut buf);
        // The same characters as the owner's sketch.
        assert_eq!(rows(&buf), SKETCH.map(str::to_string));
        // W, r and O are filled: their box ground is the tile colour, the letters dark.
        for (tile, ((x, y), (gx, gy))) in [((2, 1), (1, 2)), ((20, 3), (18, 1)), ((6, 9), (1, 10))]
            .into_iter()
            .enumerate()
        {
            assert_eq!(buf[(x, y)].symbol(), "#", "tile {tile}");
            assert_eq!(buf[(x, y)].bg, colours[tile], "tile {tile}");
            assert_eq!(buf[(x, y)].fg, FILLED_INK, "tile {tile}");
            assert_eq!(buf[(gx, gy)].bg, colours[tile], "tile {tile} ground");
        }
        // S is outlined: its letter in its colour, nothing behind.
        assert_eq!(buf[(20, 10)].symbol(), "#");
        assert_eq!(buf[(20, 10)].fg, colours[3]);
        assert_eq!(buf[(20, 10)].bg, Color::Reset);
        assert_eq!(buf[(30, 12)].bg, Color::Reset);
        // The boxes keep the border colour.
        assert_eq!(buf[(17, 8)].fg, theme.border);

        let small = Rect::new(0, 0, 10, 3);
        let mut buf = Buffer::empty(small);
        TileLogo {
            theme: &theme,
            colours,
            done: 1,
        }
        .render(small, &mut buf);
        let row: String = (0..10).map(|x| buf[(x, 1)].symbol()).collect();
        assert!(row.contains("WrOS"), "{row:?}");
        let w = (0..10).find(|&x| buf[(x, 1)].symbol() == "W").unwrap();
        assert_eq!(buf[(w, 1)].bg, colours[0]);
        assert_eq!(buf[(w + 1, 1)].fg, colours[1]);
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
