#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use super::colours::{BarColours, colour, rgb};
use super::{App, BarHit, DeskView, Theme, Title, bar_band};
use crate::geometry::to_u16;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, StatefulWidget, Widget};
use wros_graphics::unifont::{TILE_POWER, TILE_POWER_LIT, TILES, TILES_LIT};

pub(super) struct ViewTiles<'a> {
    current: DeskView,
    views: Vec<DeskView>,
    /// Which others are on the screen beside it.
    open: Vec<DeskView>,
    selected: Option<DeskView>,
    /// The desks with something on them, when there's more than the first.
    desks: Vec<usize>,
    desk: usize,
    study_due: bool,
    power_lit: bool,
    glyphs: bool,
    console: bool,
    theme: &'a Theme,
}

impl<'a> ViewTiles<'a> {
    pub(super) fn from_app(
        app: &App,
        theme: &'a Theme,
        selected: Option<DeskView>,
        lit: Option<Title>,
    ) -> Self {
        let mut desks = app.pair.desks_in_use();
        if desks == [0] || !app.pair.available {
            desks.clear();
        }
        Self {
            desks,
            desk: app.pair.desk(),
            current: app.desk_view,
            views: app.bar_views(),
            open: app.pair.shown(app.desk_view),
            selected,
            study_due: app.commonplace.study.all_due > 0,
            power_lit: lit == Some(Title::Power),
            glyphs: app.tile_glyphs,
            console: app.linux_console,
            theme,
        }
    }

    pub(super) fn areas(&self, area: Rect) -> (Rect, Rect) {
        let power_width = (if self.glyphs { 2 } else { 5 }).min(area.width);
        let space = area.width - power_width;
        let shown = self.view_count(space);
        // Leading space, two cells per tile and desk, then a divider if it fits.
        let views_width = (1 + to_u16(shown + self.desks.len()) * 2 + 1).min(space);
        (
            Rect::new(area.x, area.y, views_width, 1),
            Rect::new(area.right() - power_width, area.y, power_width, 1),
        )
    }

    fn view_count(&self, width: u16) -> usize {
        usize::from(width.saturating_sub(1) / 2).min(self.views.len())
    }
}

impl StatefulWidget for ViewTiles<'_> {
    type State = Vec<(Rect, BarHit)>;

    fn render(self, area: Rect, buf: &mut Buffer, hits: &mut Self::State) {
        let (views, power_area) = self.areas(area);
        let t = self.theme;
        // On the band, give the tiles a different ground so their lines are visible.
        let colours = bar_band(t, self.console)
            .and_then(rgb)
            .map(|bar| BarColours::new(t, bar));
        let base = if colours.is_some() {
            Style::default().bg(t.sel)
        } else {
            Style::default()
        };
        let mut spans = vec![Span::raw(" ")];
        let mut x = views.x.saturating_add(1).min(views.right());
        let shown = self.view_count(views.width);
        // Each tile is two cells: in the native renderer a square around the letter (rc31), in text
        // the letter and a space. The current view is filled; cards due light the S.
        for (n, &view) in self.views.iter().take(shown).enumerate() {
            let width = 2;
            let current = view == self.current;
            let due = view == DeskView::Study && self.study_due;
            let open = self.open.contains(&view);
            // With several on the screen, the others are quiet.
            let quiet = if self.open.len() > 1 {
                !open
            } else {
                view == DeskView::Study
            };
            let (fill, ink) = colours.as_ref().map_or_else(
                || {
                    let ink = match (due, open) {
                        (true, _) => t.warn,
                        (_, true) => t.text,
                        _ => t.dim,
                    };
                    (t.accent, ink)
                },
                |colours| {
                    let fill = colour(colours.controls[n % colours.controls.len()]);
                    (fill, if quiet && !due { t.dim } else { fill })
                },
            );
            let selected = self.selected == Some(view);
            // The font has a square for the four main views.
            if self.glyphs && n < TILES.len() {
                let (pair, style) = if current {
                    (TILES_LIT[n], base.fg(fill))
                } else {
                    (TILES[n], base.fg(ink))
                };
                let style = if selected {
                    style.add_modifier(Modifier::UNDERLINED)
                } else {
                    style
                };
                spans.push(Span::styled(String::from_iter(pair), style));
            } else {
                let ground = if current {
                    let on_fill = colours
                        .as_ref()
                        .and_then(|c| rgb(fill).map(|f| colour(c.hover_ink(f))))
                        .unwrap_or_else(|| t.accent_fg());
                    Style::default().fg(on_fill).bg(fill)
                } else {
                    base.fg(ink)
                };
                let letter = if selected {
                    ground.add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
                } else {
                    ground
                };
                let initial = view.label().chars().next().unwrap_or(' ');
                spans.push(Span::styled(initial.to_string(), letter));
                spans.push(Span::styled(" ", if current { ground } else { base }));
            }
            hits.push((Rect::new(x, views.y, width, 1), BarHit::Tile(view)));
            x += width;
        }
        for &desk in &self.desks {
            if views.right() < x + 2 {
                break;
            }
            let style = if desk == self.desk {
                Style::default().fg(t.accent_fg()).bg(t.accent)
            } else {
                base.fg(t.text)
            };
            spans.push(Span::styled(format!("{} ", desk + 1), style));
            hits.push((Rect::new(x, views.y, 2, 1), BarHit::Desk(desk)));
            x += 2;
        }
        if views.right() > x {
            spans.push(Span::styled("│", base.fg(t.border)));
        }
        Paragraph::new(Line::from(spans)).render(views, buf);

        let look: wros_shell::Theme = t.into();
        let power_style = if self.power_lit {
            wros_shell::look::highlight(look).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(t.text)
        };
        let power = if self.glyphs {
            // Lit, the power tile fills its square with the highlight, as the current view's does.
            let (pair, style) = if self.power_lit {
                (TILE_POWER_LIT, Style::default().fg(t.accent))
            } else {
                (TILE_POWER, Style::default().fg(t.text))
            };
            vec![Span::styled(String::from_iter(pair), style)]
        } else {
            vec![
                Span::styled("Po", power_style),
                Span::styled("w", power_style.add_modifier(Modifier::UNDERLINED)),
                Span::styled("er", power_style),
            ]
        };
        Paragraph::new(Line::from(power)).render(power_area, buf);
    }
}
