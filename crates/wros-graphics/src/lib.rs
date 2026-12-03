#![warn(clippy::print_stdout, clippy::print_stderr)]
#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

//! Pixel output for the early screens. Keyboard input stays on the console.

/// An exact boot-menu override covers password, progress, login and writing.
pub fn text_start() -> bool {
    std::fs::read_to_string("/proc/cmdline")
        .unwrap_or_default()
        .split_whitespace()
        .any(|word| matches!(word, "wros.unlock=text" | "wros.session=console"))
}

pub fn init(graphical: bool) -> io::Result<ratatui::Terminal<Screen<io::Stdout>>> {
    use ratatui::crossterm::{
        execute,
        terminal::{EnterAlternateScreen, enable_raw_mode},
    };
    let tty = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")?;
    enable_raw_mode()?;
    let screen = Screen::new(io::stdout(), graphical && !text_start(), &tty);
    // Drawing through DRM, the console is left untouched: a write to it ends fbcon's deferred
    // takeover and blanks the picture still on screen until this one's first frame (#165).
    if !screen.graphical() {
        execute!(io::stdout(), EnterAlternateScreen)?;
    }
    match ratatui::Terminal::new(screen) {
        Ok(terminal) => Ok(terminal),
        Err(error) => {
            ratatui::restore();
            Err(error)
        }
    }
}

use ratatui::{
    backend::{Backend, ClearType, CrosstermBackend, WindowSize},
    buffer::Cell,
    layout::{Position, Size},
};
use std::io;

#[derive(Clone, Copy)]
pub enum TextSize {
    Startup,
    Writing,
}

impl TextSize {
    /// The same font and colour adapter serves scanout and screenshot templates.
    /// Startup and writing share Unifont's 8×16 cell: Unifont is crisp only at
    /// its own size (and whole multiples of it).
    pub fn raster(self, columns: u16, rows: u16) -> Pixels {
        let _ = self;
        let mut pixels = soft_ratatui::SoftBackend {
            buffer: ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, columns, rows)),
            cursor: false,
            cursor_pos: (0, 0),
            cursor_config: soft_ratatui::CursorConfig::default(),
            char_width: unifont::CELL_WIDTH,
            char_height: unifont::CELL_HEIGHT,
            frame_count: 0,
            blink_config: soft_ratatui::BlinkConfig::default(),
            rgb_pixmap: soft_ratatui::RgbPixmap::new(
                unifont::CELL_WIDTH * usize::from(columns),
                unifont::CELL_HEIGHT * usize::from(rows),
            ),
            always_redraw_list: rustc_hash::FxHashSet::default(),
            raster_backend: unifont::Unifont {
                #[cfg(feature = "writing-bar")]
                writing_bar: matches!(self, Self::Writing),
            },
            rendered_cursor: None,
        };
        let _ = pixels.clear();
        reset_colours(&mut pixels);
        pixels
    }
}

/// The software raster every graphical screen draws into.
pub type Pixels = soft_ratatui::SoftBackend<unifont::Unifont>;

#[cfg(feature = "writing-bar")]
pub mod clock;
pub mod unifont;

#[cfg(any(target_os = "linux", test))]
mod geometry;

pub fn raster(columns: u16, rows: u16) -> Pixels {
    TextSize::Startup.raster(columns, rows)
}

fn colour(colour: ratatui::style::Color, foreground: bool) -> ratatui::style::Color {
    use ratatui::style::Color::*;
    const ANSI: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (128, 0, 0),
        (0, 128, 0),
        (128, 128, 0),
        (0, 0, 128),
        (128, 0, 128),
        (0, 128, 128),
        (192, 192, 192),
        (128, 128, 128),
        (255, 0, 0),
        (0, 255, 0),
        (255, 255, 0),
        (0, 0, 255),
        (255, 0, 255),
        (0, 255, 255),
        (255, 255, 255),
    ];
    let index = match colour {
        Rgb(..) => return colour,
        Reset => {
            return if foreground {
                Rgb(221, 221, 221)
            } else {
                Rgb(0, 0, 0)
            };
        }
        Black => 0,
        Red => 1,
        Green => 2,
        Yellow => 3,
        Blue => 4,
        Magenta => 5,
        Cyan => 6,
        Gray => 7,
        DarkGray => 8,
        LightRed => 9,
        LightGreen => 10,
        LightYellow => 11,
        LightBlue => 12,
        LightMagenta => 13,
        LightCyan => 14,
        White => 15,
        Indexed(index) => index,
    };
    let (r, g, b) = match index {
        0..=15 => ANSI[usize::from(index)],
        16..=231 => {
            let cube = [0, 95, 135, 175, 215, 255];
            let n = usize::from(index - 16);
            (cube[n / 36], cube[n / 6 % 6], cube[n % 6])
        }
        _ => {
            let gray = 8 + 10 * (index - 232);
            (gray, gray, gray)
        }
    };
    Rgb(r, g, b)
}

fn normalize(cell: &mut Cell) {
    cell.fg = colour(cell.fg, true);
    cell.bg = colour(cell.bg, false);
}

fn reset_colours(pixels: &mut Pixels) {
    for cell in &mut pixels.buffer.content {
        normalize(cell);
    }
    pixels.redraw();
    let area = pixels.buffer.area;
    let all: Vec<_> = (0..area.height)
        .flat_map(|y| (0..area.width).map(move |x| (x, y)))
        .collect();
    repair_wide(pixels, all.into_iter());
}

/// A two-cell character (Chinese, Japanese, Korean) is drawn across its own
/// cell and the next; drawing that next cell's blank afterwards would cut it
/// in half. Draw the wide character again over any cell just touched.
fn repair_wide(pixels: &mut Pixels, touched: impl Iterator<Item = (u16, u16)>) {
    use unicode_width::UnicodeWidthStr;
    for (x, y) in touched {
        if x == 0 {
            continue;
        }
        let left = pixels.buffer[(x - 1, y)].clone();
        if left.symbol().width() < 2 {
            continue;
        }
        soft_ratatui::RasterBackend::draw_cell(
            &mut pixels.raster_backend,
            x - 1,
            y,
            &left,
            &mut pixels.always_redraw_list,
            false,
            false,
            pixels.char_width,
            pixels.char_height,
            &mut pixels.rgb_pixmap,
        );
    }
}

fn draw_pixels<'a, I>(pixels: &mut Pixels, cells: I)
where
    I: Iterator<Item = (u16, u16, &'a Cell)>,
{
    let cells: Vec<_> = cells
        .map(|(x, y, cell)| {
            let mut cell = cell.clone();
            normalize(&mut cell);
            (x, y, cell)
        })
        .collect();
    pixels
        .draw(cells.iter().map(|(x, y, cell)| (*x, *y, cell)))
        .unwrap();
    repair_wide(pixels, cells.iter().map(|(x, y, _)| (*x, *y)));
}

#[cfg(target_os = "linux")]
mod kms;

/// The text backend is kept available even in builds with graphical output.
pub struct Screen<W: io::Write> {
    console: CrosstermBackend<W>,
    #[cfg(target_os = "linux")]
    graphics: Option<kms::Display>,
}

impl<W: io::Write> Screen<W> {
    pub fn new(writer: W, graphical: bool, tty: &std::fs::File) -> Self {
        Self::with_text_size(writer, graphical, tty, TextSize::Startup)
    }

    pub fn with_text_size(writer: W, graphical: bool, tty: &std::fs::File, size: TextSize) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = (graphical, tty, size);
        Self {
            console: CrosstermBackend::new(writer),
            #[cfg(target_os = "linux")]
            graphics: graphical
                .then(|| kms::Display::open(tty, size))
                .and_then(Result::ok),
        }
    }

    pub fn graphical(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            self.graphics.is_some()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    /// logind's native input controller changes VT modes on acquisition. The
    /// renderer reclaims its own VT signals and releases control on handoff.
    pub fn reclaim(&mut self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut self.graphics {
            display.reclaim()?;
        }
        Ok(())
    }

    /// Position the pointer without adding it to the application's cells.
    pub fn pointer(&mut self, cell: Position, pixels: Option<(u16, u16)>) {
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut self.graphics {
            display.pointer(cell, pixels);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (cell, pixels);
    }

    pub fn pointer_focus(&mut self, focused: bool) {
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut self.graphics {
            display.pointer_focus(focused);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = focused;
    }

    /// Another screen has put its own frame on the display in place of this one's. Dropped,
    /// such a screen leaves the display, the VT and the console as that one set them.
    pub fn superseded(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut self.graphics {
            return display.superseded();
        }
        false
    }

    /// Times the console took the display back and this screen put its frame back up.
    pub fn retaken(&self) -> u32 {
        #[cfg(target_os = "linux")]
        if let Some(display) = &self.graphics {
            return display.retaken;
        }
        0
    }

    /// For the lock screen: refuse every switch away from this VT and keep DRM master until the
    /// end (#158). False for a text screen, which must hold the VT itself.
    pub fn hold_for_lock(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut self.graphics {
            display.hold_for_lock();
            return true;
        }
        false
    }

    /// A VT switch away or back waits for the next flush.
    pub fn vt_switch_pending(&self) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(display) = &self.graphics {
            return display.vt_switch_pending();
        }
        false
    }

    /// Times something set the VT to text mode under this screen and it set graphics mode back.
    pub fn text_resets(&self) -> u32 {
        #[cfg(target_os = "linux")]
        if let Some(display) = &self.graphics {
            return display.text_resets;
        }
        0
    }

    /// Drop DRM master and restore the console before the independent locker starts.
    pub fn suspend(&mut self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        {
            if let Some(display) = &mut self.graphics {
                display.restore()?;
            }
            self.graphics = None;
        }
        Ok(())
    }
}

macro_rules! delegate {
    ($self:ident, $method:ident $(, $arg:expr)*) => {{
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut $self.graphics {
            return display.pixels.$method($($arg),*).map_err(io::Error::other);
        }
        $self.console.$method($($arg),*)
    }};
}

impl<W: io::Write> Backend for Screen<W> {
    type Error = io::Error;
    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut self.graphics {
            draw_pixels(&mut display.pixels, content);
            return Ok(());
        }
        self.console.draw(content)
    }
    fn hide_cursor(&mut self) -> io::Result<()> {
        delegate!(self, hide_cursor)
    }
    fn show_cursor(&mut self) -> io::Result<()> {
        delegate!(self, show_cursor)
    }
    fn get_cursor_position(&mut self) -> io::Result<Position> {
        delegate!(self, get_cursor_position)
    }
    fn set_cursor_position<P: Into<Position>>(&mut self, p: P) -> io::Result<()> {
        delegate!(self, set_cursor_position, p)
    }
    fn clear(&mut self) -> io::Result<()> {
        self.clear_region(ClearType::All)
    }
    fn clear_region(&mut self, kind: ClearType) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut self.graphics {
            display.pixels.clear_region(kind).unwrap();
            reset_colours(&mut display.pixels);
            return Ok(());
        }
        self.console.clear_region(kind)
    }
    fn size(&self) -> io::Result<Size> {
        #[cfg(target_os = "linux")]
        if let Some(display) = &self.graphics {
            return display.pixels.size().map_err(io::Error::other);
        }
        self.console.size()
    }
    fn window_size(&mut self) -> io::Result<WindowSize> {
        delegate!(self, window_size)
    }
    fn flush(&mut self) -> io::Result<()> {
        #[cfg(target_os = "linux")]
        if let Some(display) = &mut self.graphics {
            display.pixels.flush().map_err(io::Error::other)?;
            return display.present();
        }
        self.console.flush()
    }
}

/// XRGB8888 scanout, including the device's row padding and unused lower rows.
fn copy_rgb(rgb: &[u8], width: usize, height: usize, target: &mut [u8], pitch: usize, rows: usize) {
    copy_rgb_with_progress(rgb, width, height, target, pitch, rows, |_, _| {});
}

fn copy_rgb_with_progress(
    rgb: &[u8],
    width: usize,
    height: usize,
    target: &mut [u8],
    pitch: usize,
    rows: usize,
    mut copied: impl FnMut(&[u8], usize),
) {
    // This is live scanout. Keep each previous visible row until its new pixels
    // arrive; clearing the whole mapping first exposes a blackout (#106).
    let mut written = 0;
    for (row, source) in rgb
        .chunks_exact(width * 3)
        .take(height.min(rows))
        .enumerate()
    {
        let Some(dest) = target.get_mut(row * pitch..(row + 1) * pitch) else {
            break;
        };
        let visible_bytes = (source.len() / 3).min(dest.len() / 4) * 4;
        for (pixel, out) in source
            .as_chunks::<3>()
            .0
            .iter()
            .zip(dest.as_chunks_mut::<4>().0.iter_mut())
        {
            out.copy_from_slice(&[pixel[2], pixel[1], pixel[0], 0]);
        }
        dest[visible_bytes..].fill(0);
        written = row + 1;
        copied(target, row + 1);
    }
    target[written * pitch..].fill(0);
}

/// The native pointer is a scanout overlay, never part of the writing buffer.
fn pointer_sprite(
    target: &mut [u8],
    pitch: usize,
    rows: usize,
    width: usize,
    at: (u16, u16),
    alpha: u8,
) {
    const ARROW: [&[u8]; 16] = [
        b"X.........",
        b"XX........",
        b"XOX.......",
        b"XOOX......",
        b"XOOOX.....",
        b"XOOOOX....",
        b"XOOOOOX...",
        b"XOOOOOOX..",
        b"XOOOOOOOX.",
        b"XOOOOXXXXX",
        b"XOOXOX....",
        b"XOX.OX....",
        b"XX..XOX...",
        b"X...XOX...",
        b".....XOX..",
        b".....XXX..",
    ];
    for (dy, row) in ARROW.iter().enumerate() {
        let y = usize::from(at.1) + dy;
        if y >= rows {
            break;
        }
        for (dx, &pixel) in row.iter().enumerate() {
            let x = usize::from(at.0) + dx;
            if pixel == b'.' || x >= width || x * 4 + 4 > pitch {
                continue;
            }
            if let Some(out) = target.get_mut(y * pitch + x * 4..y * pitch + x * 4 + 4) {
                let colour = if pixel == b'O' { 255 } else { 0 };
                out.copy_from_slice(&[colour, colour, colour, alpha]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_graphical_font_renders_distinct_braille_dot_patterns() {
        use super::{Backend, Cell, raster};
        use ratatui::style::Color;

        let draw = |glyph| {
            let mut pixels = raster(1, 1);
            let mut cell = Cell::new(" ");
            cell.set_char(glyph)
                .set_fg(Color::White)
                .set_bg(Color::Black);
            super::draw_pixels(&mut pixels, [(0, 0, &cell)].into_iter());
            pixels.flush().unwrap();
            pixels.get_pixmap_data().to_vec()
        };
        let top = draw('⠉');
        let bottom = draw('⣀');
        assert!(top.iter().any(|&value| value > 100));
        assert!(bottom.iter().any(|&value| value > 100));
        assert!(top != bottom, "both dot patterns drew the same pixels");
    }

    #[test]
    fn native_pixels_start_and_clear_black_and_use_terminal_palette_colours() {
        use super::*;
        use ratatui::style::Color;
        let mut pixels = raster(2, 1);
        assert!(pixels.get_pixmap_data().iter().all(|&b| b == 0));
        let mut cyan = Cell::new("█");
        cyan.set_fg(Color::Cyan);
        let mut red = Cell::new("█");
        red.set_fg(Color::Indexed(196));
        draw_pixels(&mut pixels, [(0, 0, &cyan), (1, 0, &red)].into_iter());
        assert!(
            pixels
                .get_pixmap_data()
                .as_chunks::<3>()
                .0
                .contains(&[0, 128, 128])
        );
        assert!(
            pixels
                .get_pixmap_data()
                .as_chunks::<3>()
                .0
                .contains(&[255, 0, 0])
        );
        pixels.clear().unwrap();
        reset_colours(&mut pixels);
        assert!(pixels.get_pixmap_data().iter().all(|&b| b == 0));
    }

    #[test]
    fn rgb_rows_respect_drm_pitch_and_black_margins() {
        let mut target = vec![0xff; 24];
        super::copy_rgb(&[1, 2, 3, 4, 5, 6], 2, 1, &mut target, 12, 2);
        assert_eq!(
            target,
            [
                3, 2, 1, 0, 6, 5, 4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
            ]
        );
    }

    #[test]
    fn rgb_rows_remain_visible_until_their_replacements_are_copied() {
        let mut target = [90, 80, 70, 0, 60, 50, 40, 0];
        super::copy_rgb_with_progress(
            &[1, 2, 3, 4, 5, 6],
            1,
            2,
            &mut target,
            4,
            2,
            |visible, rows| {
                if rows == 1 {
                    assert_eq!(&visible[..4], &[3, 2, 1, 0]);
                    assert_eq!(
                        &visible[4..],
                        &[60, 50, 40, 0],
                        "scanout must retain the previous lower row until its replacement is copied"
                    );
                }
            },
        );
        assert_eq!(target, [3, 2, 1, 0, 6, 5, 4, 0]);
    }

    #[test]
    fn pointer_overlay_clips_at_the_screen_edge_and_preserves_row_padding() {
        let mut pixels = vec![0x66; 20 * 18];
        super::pointer_sprite(&mut pixels, 20, 18, 4, (3, 17), 0);
        assert_eq!(&pixels[17 * 20 + 12..17 * 20 + 16], &[0, 0, 0, 0]);
        for row in pixels.as_chunks::<20>().0 {
            assert_eq!(&row[16..], &[0x66; 4]);
        }
        assert!(pixels[..17 * 20].iter().all(|&byte| byte == 0x66));
        let mut pixels = vec![0x66; 64 * 18];
        super::pointer_sprite(&mut pixels, 64, 18, 16, (0, 0), 0);
        assert_eq!(&pixels[2 * 64 + 4..2 * 64 + 8], &[255, 255, 255, 0]);
    }
}
