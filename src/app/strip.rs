//! The names at the top of a tile that holds more than one view.

use grimoire_core::unicode_width::UnicodeWidthStr;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::Span;

use super::App;
use super::outline::DeskView;
use super::overlays::bar_band;
use crate::theme::Theme;

/// Rows that must be left for the view under a stack of names.
const ROOM: u16 = 6;

impl App {
    /// Draw them and give the room that is left for the view.
    pub(crate) fn draw_strip(&mut self, f: &mut Frame, area: Rect, t: &Theme) -> Rect {
        self.strip_hits.clear();
        let Some(tabs) = self.pair.strip(self.desk_view) else {
            return area;
        };
        let (views, rows) = (tabs.views(), tabs.rows());
        // A stack that would push the page out of a short tile shows as tabs.
        let stacked = tabs.stacked && area.height >= rows + ROOM;
        let rows = if stacked { rows } else { 1 };
        if area.height <= rows || area.width == 0 {
            return area;
        }
        let strip = Rect {
            height: rows,
            ..area
        };
        // As the menu titles on the same ground: the quiet grey can't be read on it.
        let mut ground = Style::default().fg(t.text);
        if let Some(band) = bar_band(t, self.linux_console) {
            ground = ground.bg(band);
        }
        f.buffer_mut().set_style(strip, ground);
        self.strip_hits = places(&views, strip, stacked, self.desk_view);
        for &(at, view) in &self.strip_hits {
            let style = if view == self.desk_view {
                Style::default()
                    .fg(t.accent)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                ground
            };
            f.buffer_mut().set_style(at, style);
            let name = if at.width < 3 {
                view.label().to_string()
            } else {
                format!(" {} ", view.label())
            };
            f.render_widget(Span::styled(name, style), at);
        }
        Rect {
            y: area.y + rows,
            height: area.height - rows,
            ..area
        }
    }

    /// Show the view whose name is there.
    pub(crate) fn strip_click(&mut self, x: u16, y: u16) -> bool {
        let on = |(at, _): &&(Rect, DeskView)| at.contains((x, y).into());
        let Some(&(_, view)) = self.strip_hits.iter().find(on) else {
            return false;
        };
        self.switch_desk_view(view);
        true
    }
}

fn places(
    views: &[DeskView],
    strip: Rect,
    stacked: bool,
    active: DeskView,
) -> Vec<(Rect, DeskView)> {
    if stacked {
        let row = |(y, &view)| {
            (
                Rect {
                    y,
                    height: 1,
                    ..strip
                },
                view,
            )
        };
        return (strip.y..).zip(views).map(row).collect();
    }
    let limit = usize::from(strip.width);
    let views = if views.len() > limit {
        let start = views
            .iter()
            .position(|v| *v == active)
            .unwrap_or(0)
            .min(views.len() - limit);
        &views[start..start + limit]
    } else {
        views
    };
    let wide = |view: &DeskView| view.label().width() as u16 + 2;
    let all: u16 = views.iter().map(wide).sum();
    // Too narrow for every name: the same room for each.
    let each = (all > strip.width).then(|| strip.width / views.len() as u16);
    let mut x = strip.x;
    let mut out = Vec::with_capacity(views.len());
    for &view in views {
        let width = each.unwrap_or_else(|| wide(&view));
        out.push((Rect { x, width, ..strip }, view));
        x += width;
    }
    out
}

#[test]
fn r2_app_narrow_tabs() {
    use DeskView::{Outline, Read, Write};
    let tabs = places(
        &[Write, Read, Outline],
        Rect::new(0, 0, 2, 1),
        false,
        Outline,
    );
    assert!(tabs.iter().any(|(r, v)| *v == Outline && r.width > 0));
}
