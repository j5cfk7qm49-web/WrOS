#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use super::{MAX_ROWS, Theme, bar_band};
use crate::geometry::to_u16;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, StatefulWidget, Widget};

/// A quick control above a gauge on the info bar.
pub(in crate::app::overlays) struct Panel<'a> {
    rows: Vec<Line<'static>>,
    anchor: Rect,
    sel: usize,
    console: bool,
    theme: &'a Theme,
}

impl<'a> Panel<'a> {
    pub(in crate::app::overlays) fn new(
        rows: Vec<Line<'static>>,
        anchor: Rect,
        sel: usize,
        console: bool,
        theme: &'a Theme,
    ) -> Self {
        Self {
            rows,
            anchor,
            sel,
            console,
            theme,
        }
    }
}

impl StatefulWidget for Panel<'_> {
    type State = (Rect, usize);

    fn render(self, area: Rect, buf: &mut Buffer, hit: &mut Self::State) {
        let Self {
            rows,
            anchor,
            sel,
            console,
            theme: t,
        } = self;
        let sel = sel.min(rows.len() - 1);
        let right = anchor.right().min(area.right());
        let width = rows.iter().map(Line::width).max().unwrap_or(0) + 5;
        let width = to_u16(width).min(right.saturating_sub(area.x));
        let room = usize::from(anchor.y.saturating_sub(area.y));
        let shown = rows.len().min(MAX_ROWS).min(room);
        let start = (sel + 1).saturating_sub(shown);
        let h = to_u16(shown);
        let panel = Rect::new(right - width, anchor.y - h, width, h);
        *hit = (panel, start);
        let background = PanelBackground::new(console, t);
        let inner = panel_inner(panel);
        let band = background.band;
        background.render(panel, buf);
        for (offset, mut line) in rows.into_iter().skip(start).take(shown).enumerate() {
            let at = Rect::new(inner.x, inner.y + to_u16(offset), inner.width, 1);
            let marker = if start + offset == sel {
                let style = light_panel_row(buf, panel, at.y, console, t);
                line.style = style;
                for span in &mut line.spans {
                    span.style = span.style.patch(style);
                }
                if console {
                    "> "
                } else {
                    wros_shell::look::MARKER
                }
            } else {
                line.style = Style::default().fg(t.text).bg(band);
                "  "
            };
            line.spans.insert(0, Span::raw(marker));
            Paragraph::new(line).render(at, buf);
        }
    }
}

/// The Platinum band shared by dropdowns and widget panels.
pub(super) struct PanelBackground<'a> {
    console: bool,
    theme: &'a Theme,
    pub(super) band: Color,
}

impl<'a> PanelBackground<'a> {
    pub(super) fn new(console: bool, theme: &'a Theme) -> Self {
        Self {
            console,
            theme,
            band: bar_band(theme, console).unwrap_or(theme.sel),
        }
    }
}

pub(super) fn panel_inner(rect: Rect) -> Rect {
    Rect::new(
        rect.x.saturating_add(1),
        rect.y,
        rect.width.saturating_sub(2),
        rect.height,
    )
}

impl Widget for PanelBackground<'_> {
    fn render(self, rect: Rect, buf: &mut Buffer) {
        Clear.render(rect, buf);
        let t = self.theme;
        let linux_console = self.console;
        let band = self.band;
        for cy in rect.top()..rect.bottom() {
            for cx in rect.left()..rect.right() {
                let cell = &mut buf[(cx, cy)];
                cell.set_fg(t.text).set_bg(band);
                if linux_console && (cx == rect.left() || cx + 1 == rect.right()) {
                    cell.set_symbol("│").set_fg(t.border);
                }
            }
        }
    }
}

pub(super) fn light_panel_row(
    buf: &mut Buffer,
    panel: Rect,
    y: u16,
    linux_console: bool,
    t: &Theme,
) -> Style {
    let fg = t.accent_fg();
    if !linux_console {
        for x in panel.left()..panel.right() {
            buf[(x, y)].set_fg(fg).set_bg(t.accent);
        }
    }
    Style::default().fg(fg).bg(t.accent)
}
