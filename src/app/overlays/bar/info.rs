#![warn(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use super::colours::{BLACK, BarColours, Rgb, WHITE, colour, mix, rgb};
use super::top::ranked_marks;
use super::{App, DeskView, Overlay, Theme, bar_band, fit_text, hit, paint_band};
use crate::gauges::{self, BarStyle, Gauges, Item};
use crate::geometry::to_u16;
use crate::ui::{info_separator, thousands};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{StatefulWidget, Widget};
use std::time::{Instant, SystemTime};

pub(crate) struct InfoBar<'a> {
    text: String,
    items: Vec<(Item, String)>,
    gauges: Gauges,
    style: BarStyle,
    colours: Option<BarColours>,
    pointer: Option<(u16, u16)>,
    control: Option<gauges::Widget>,
    #[cfg(all(target_os = "linux", feature = "gui-drm"))]
    clock: Option<crate::app::wros::bar_clock::Face>,
    theme: &'a Theme,
}

impl<'a> InfoBar<'a> {
    pub(crate) fn from_app(app: &App, theme: &'a Theme, now: Instant) -> Self {
        let light = app
            .deck
            .light_flash
            .is_some_and(|at| now.saturating_duration_since(at) < gauges::LIGHT_SHOWN);
        let gauges = app.deck.gauges;
        let colours = bar_band(theme, app.linux_console)
            .and_then(rgb)
            .map(|bar| BarColours::new(theme, bar));
        let style = if colours.is_none() {
            BarStyle::Console {
                cue: app.console_bar_cue,
            }
        } else if app.tile_glyphs {
            BarStyle::Native
        } else {
            BarStyle::Symbols
        };
        let control = match app.overlay {
            Overlay::Bar { control, .. } => control,
            _ => None,
        };
        Self {
            text: info_section(app),
            items: gauges.items(false, style.console(), light, &app.deck.clock),
            style,
            colours,
            gauges,
            pointer: if matches!(app.overlay, Overlay::None | Overlay::Bar { .. }) {
                app.bar_pointer
            } else {
                None
            },
            control,
            #[cfg(all(target_os = "linux", feature = "gui-drm"))]
            clock: app.deck.bar_clock.face,
            theme,
        }
    }

    fn cap(
        &self,
        item: Item,
        value: &str,
        colours: &BarColours,
        lit: bool,
        rect: Rect,
        buf: &mut Buffer,
    ) {
        let Some(control) = item.widget() else { return };
        let ink = colours.controls[control.colour_slot()];
        let mut icon_cap = colours.icon_cap;
        let mut value_cap = colours.value_cap;
        let mut icon = ink;
        let mut text = colours.value_ink(self.theme.text);
        let mut cue = mix(value_cap, rgb(self.theme.text).unwrap_or(text), 0.55);

        let low = item == Item::Battery && self.gauges.low_battery();
        if low {
            value_cap = rgb(self.theme.warn).unwrap_or([185, 35, 30]);
            icon_cap = mix(value_cap, BLACK, 0.25);
            (icon, text, cue) = (WHITE, WHITE, WHITE);
        } else if lit {
            value_cap = ink;
            icon_cap = mix(ink, BLACK, 0.22);
            let dark = colours.hover_ink(ink);
            (icon, text, cue) = (dark, dark, dark);
        }
        let mut text_style = cap_style(text, value_cap);
        let mut cue_style = cap_style(cue, value_cap);
        if low && lit {
            // Keep the warning colours, with the same underline for hover and keyboard focus.
            text_style = text_style.add_modifier(Modifier::UNDERLINED);
            cue_style = cue_style.add_modifier(Modifier::UNDERLINED);
        }

        let icon_style = cap_style(icon, icon_cap);
        let mut spans = vec![Span::styled("▐", cap_style(icon_cap, colours.bar))];
        let native = matches!(self.style, BarStyle::Native);
        let native_clock = native && item == Item::Clock;
        if native_clock {
            // Also gives a readable cell to TestBackend when there is no rasterizer.
            spans.push(Span::styled("◷ ", icon_style));
        } else if native {
            if let Some(pair) = self.gauges.level_icon(item) {
                spans.push(Span::styled(String::from_iter(pair), icon_style));
            }
        } else {
            let symbol = self.gauges.symbol(item);
            if let (Item::Wifi, Some(gauges::Wifi::Signal { thirds, .. }), false) =
                (item, self.gauges.wifi, lit)
            {
                spans.extend(symbol.chars().enumerate().map(|(i, ch)| {
                    let style = if i < usize::from(thirds) {
                        icon_style
                    } else {
                        icon_style.fg(self.theme.dim)
                    };
                    Span::styled(ch.to_string(), style)
                }));
            } else {
                spans.push(Span::styled(symbol, icon_style));
            }
        }
        spans.extend([
            Span::styled(" ", icon_style),
            Span::styled("▌", cap_style(icon_cap, value_cap)),
            Span::styled(value, text_style),
            Span::styled(" ", cap_style(text, value_cap)),
            Span::styled("▴", cue_style),
            Span::styled("▌", cap_style(value_cap, colours.bar)),
        ]);
        Line::from(spans).render(rect, buf);

        #[cfg(all(target_os = "linux", feature = "gui-drm"))]
        if native_clock && let Some(face) = self.clock {
            let [moon, _, sun, _] = colours.controls;
            let (hours, seconds) = if face.hour < 12 {
                (sun, moon)
            } else {
                (moon, sun)
            };
            let quarter = if colours.light {
                [0x14; 3]
            } else {
                [0xf2, 0xef, 0xe6]
            };
            let inks = if lit {
                [icon; 4]
            } else {
                [hours, seconds, quarter, colours.icon_ink(face.sky)]
            };
            let [left, right] =
                wros_graphics::clock::symbols(face.hour, face.minute, face.second, inks);
            buf[(rect.x + 1, rect.y)].set_symbol(&left);
            buf[(rect.x + 2, rect.y)].set_symbol(&right);
        }
    }
}

fn cap_style(ink: Rgb, ground: Rgb) -> Style {
    Style::default().fg(colour(ink)).bg(colour(ground))
}

impl StatefulWidget for InfoBar<'_> {
    type State = Vec<(Rect, gauges::Widget)>;

    fn render(mut self, area: Rect, buf: &mut Buffer, hits: &mut Self::State) {
        if area.is_empty() {
            return;
        }
        let t = self.theme;
        let console = self.style.console();
        let width = usize::from(area.width);
        let text_width = Span::raw(self.text.as_str()).width();
        let reserved = text_width.min(width / 2);
        let items = gauges::fit(
            std::mem::take(&mut self.items),
            width.saturating_sub(reserved + 1),
            self.style,
            self.gauges,
        );
        let item_width = |item, text: &str| gauges::item_width(item, text, self.style, self.gauges);
        let gauge_width: usize = items
            .iter()
            .map(|(item, text)| item_width(*item, text))
            .sum();
        let left = fit_text(&self.text, width.saturating_sub(gauge_width + 2), console);
        Line::styled(format!(" {left}"), Style::default().fg(t.text)).render(area, buf);

        let mut x = area.right() - to_u16(gauge_width);
        let focused = self
            .control
            .filter(|&control| items.iter().any(|(item, _)| item.widget() == Some(control)));
        for (item, text) in items {
            let width = to_u16(item_width(item, &text));
            let rect = Rect::new(x, area.y, width - 1, 1);
            x += width;
            let Some(control) = item.widget() else {
                Line::styled(text, Style::default().fg(t.dim)).render(rect, buf);
                continue;
            };
            hits.push((rect, control));
            let lit = focused.map_or_else(
                || self.pointer.is_some_and(|(x, y)| hit(rect, x, y)),
                |focus| focus == control,
            );
            if let Some(colours) = &self.colours {
                self.cap(item, &text, colours, lit, rect, buf);
            } else {
                let mut style = Style::default().fg(t.text);
                if lit {
                    style = style.add_modifier(Modifier::REVERSED);
                }
                Line::styled(format!("[{text}{}]", self.style.console_cue()), style)
                    .render(rect, buf);
            }
        }
        paint_band(buf, area, t, console);
    }
}

fn info_section(app: &App) -> String {
    match app.desk_view {
        DeskView::Read => crate::app::read::info(app),
        DeskView::Outline => crate::app::outline::info(app).unwrap_or_default(),
        DeskView::Study => crate::app::study::info(app),
        DeskView::Write => {
            if let Some(selection) = app.editor.selected_text() {
                let words = grimoire_core::notes::count_words(&selection);
                return format!("{} words selected", thousands(words));
            }
            let Some(scene) = app.open.map(|i| &app.project.nodes[i]) else {
                return String::new();
            };
            // The editor's title already shows the chapter, the scene, its words and its goal, and
            // the outline shows the project: only what neither shows goes here (the owner's rule).
            let mut details = Vec::new();
            if !app.deck.state.current().outline || app.rect_tree.is_empty() {
                details.push(app.project.meta.title.clone());
            }
            details.extend(
                scene
                    .status
                    .iter()
                    .filter(|s| !s.trim().is_empty())
                    .cloned(),
            );
            if let Some(modified) = scene.stat.and_then(|stat| stat.modified) {
                let age = SystemTime::now()
                    .duration_since(modified)
                    .unwrap_or_default();
                details.push(format!("edited {} min ago", age.as_secs() / 60));
            }
            details.join(info_separator(app.linux_console))
        }
    }
}

pub(crate) struct FocusWarning<'a> {
    text: String,
    theme: &'a Theme,
    console: bool,
}

impl Widget for FocusWarning<'_> {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let shown = fit_text(&self.text, usize::from(area.width), self.console);
        Line::styled(shown, Style::default().fg(self.theme.warn)).render(area, buf);
        paint_band(buf, area, self.theme, self.console);
    }
}

pub(crate) fn focus_warning<'a>(app: &App, t: &'a Theme) -> Option<FocusWarning<'a>> {
    let marks = ranked_marks(app, t, true);
    let warnings = marks
        .iter()
        .map(|(text, _, _)| text.as_str())
        .chain(app.deck.battery.countdown_warning());
    let text = warnings.collect::<Vec<_>>().join("  ");
    (!text.is_empty()).then_some(FocusWarning {
        text,
        theme: t,
        console: app.linux_console,
    })
}
