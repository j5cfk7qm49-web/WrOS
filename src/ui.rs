//! Rendering. Panes, bottom bars, and the theme picker overlay.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Padding, Paragraph};
use std::time::Instant;

use crate::app::outline::DeskView;
use crate::app::overlays::bar::{InfoBar, ProgressBar, ProgressState, TopBar, focus_warning};
use crate::app::{App, Focus, Overlay};
use crate::scene::{self, Ink, Mode, Phase};
use crate::theme::Theme;
use grimoire_core::create::{self, New};
use grimoire_core::documents::Pane;
use grimoire_core::project::{Area, Kind};

/// Wide enough that the scene's 28 columns fit inside the border.
pub const LEFT_W: u16 = (scene::W + 2) as u16;

const SCENE_H: u16 = (scene::H + 2) as u16;
const MIN_TREE: u16 = 6;
const MIN_LEFT: u16 = 18;
const MIN_EDIT: u16 = 24;

#[cfg(test)]
pub fn draw(
    f: &mut Frame,
    app: &mut App,
    motion: Option<(&mut crate::motion::Motion, bool)>,
) -> bool {
    draw_with_pictures(f, app, motion, None)
}

pub fn draw_with_pictures(
    f: &mut Frame,
    app: &mut App,
    motion: Option<(&mut crate::motion::Motion, bool)>,
    pictures: Option<&mut crate::display::FramePictures>,
) -> bool {
    let area = f.area();
    draw_surface(f, app, motion, pictures, area, false, false)
}

#[cfg(target_os = "linux")]
pub(crate) fn narrow_desk_tile(width: u16, height: u16) -> bool {
    width < crate::app::layout::MIN_VIEW_COLS || height < crate::app::layout::MIN_VIEW_ROWS
}

#[cfg(target_os = "linux")]
pub(crate) fn desk_tile_notice(
    width: u16,
    height: u16,
    grip: Option<crate::app::pair::Orientation>,
    tiled: bool,
    modal: bool,
) -> bool {
    use crate::app::pair::Orientation;
    let width = width.saturating_sub(u16::from(grip == Some(Orientation::Horizontal)));
    let height = height.saturating_sub(u16::from(grip == Some(Orientation::Vertical)));
    (tiled || modal) && narrow_desk_tile(width, height)
}

#[cfg(target_os = "linux")]
pub fn draw_desk_tile(
    f: &mut Frame,
    app: &mut App,
    pictures: Option<&mut crate::display::FramePictures>,
    grip: Option<crate::app::pair::Orientation>,
    compact: bool,
    fullscreen: bool,
) {
    use crate::app::pair::Orientation;
    let mut area = f.area();
    let modal = app.box_in_view();
    let notice = desk_tile_notice(area.width, area.height, grip, compact && !fullscreen, modal);
    if let Some(grip) = grip {
        let (divider, mark) = match grip {
            Orientation::Horizontal => {
                area.width = area.width.saturating_sub(1);
                (Rect::new(area.right(), area.y, 1, area.height), "│")
            }
            Orientation::Vertical => {
                area.height = area.height.saturating_sub(1);
                (Rect::new(area.x, area.bottom(), area.width, 1), "─")
            }
        };
        let mut style = Style::default().fg(app.theme.dim);
        if let Some(bg) = app.theme.bg {
            style = style.bg(bg);
        }
        for row in divider.y..divider.bottom() {
            for col in divider.x..divider.right() {
                f.buffer_mut().set_string(col, row, mark, style);
            }
        }
    }
    if notice {
        app.screen = (area.width, area.height);
        app.clear_view_rects();
        let mut style = Style::default().fg(app.theme.text);
        if let Some(bg) = app.theme.bg {
            style = style.bg(bg);
        }
        f.render_widget(Block::default().style(style), area);
        let text = if !modal {
            crate::app::layout::TOO_NARROW
        } else if fullscreen || area.height == 1 {
            "Esc: close"
        } else {
            "Esc: close\nCtrl-D then F1 for help"
        };
        let msg = Paragraph::new(text)
            .style(style)
            .alignment(ratatui::layout::Alignment::Center)
            .wrap(ratatui::widgets::Wrap { trim: true });
        let offset = area.height.saturating_sub(3) / 2;
        f.render_widget(
            msg,
            Rect::new(area.x, area.y + offset, area.width, area.height - offset),
        );
        return;
    }
    draw_surface(f, app, None, pictures, area, compact, fullscreen);
}

/// Cloned once per frame so sub-renderers can read the theme while `app`
/// stays mutably borrowed for scroll and rect bookkeeping.
fn frame_theme(app: &App) -> Theme {
    if app.linux_console {
        let mut t = app.theme.for_console();
        // The console keeps only the top bit of each channel for a background, so
        // every theme's dark selection shade turns black there: use its own blue.
        t.sel = ratatui::style::Color::Blue;
        return t;
    }
    app.theme.clone()
}

/// The last touches on a finished frame: the theme's own ground under
/// everything, and words that read on every highlight in `content`.
fn finish(buf: &mut ratatui::buffer::Buffer, t: &Theme, area: Rect, content: Rect) {
    if let Some(canvas) = t.bg {
        let fill = area.intersection(buf.area);
        for y in fill.top()..fill.bottom() {
            for x in fill.left()..fill.right() {
                let cell = &mut buf[(x, y)];
                if cell.bg == ratatui::style::Color::Reset {
                    cell.set_bg(canvas);
                }
                if cell.fg == ratatui::style::Color::Reset {
                    cell.set_fg(t.text);
                }
            }
        }
    }
    keep_highlights_legible(buf, t, content);
    if t.is_rainbow() {
        paint_rainbow(buf, t.accent, rainbow_phase());
    }
}

/// The top line on a surface of its own, across the whole screen.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn draw_top_bar(f: &mut Frame, app: &App) {
    let t = frame_theme(app);
    let area = f.area();
    app.bar_hits.borrow_mut().clear();
    f.render_stateful_widget(
        TopBar::from_app(app, &t, true),
        Rect { height: 1, ..area },
        &mut *app.bar_hits.borrow_mut(),
    );
    finish(f.buffer_mut(), &t, area, Rect::default());
}

/// The two lines at the bottom on a surface of their own. `first` is the row of
/// the screen it starts at: what a click lands on is kept in rows of the screen.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn draw_bottom_bars(f: &mut Frame, app: &mut App, first: u16) {
    let t = frame_theme(app);
    let area = f.area();
    let [info, progress] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
    let now = Instant::now();
    app.widget_hits.clear();
    app.progress_hit = Rect::default();
    f.render_stateful_widget(InfoBar::from_app(app, &t, now), info, &mut app.widget_hits);
    f.render_stateful_widget(
        ProgressBar::from_app(app, &t, now),
        progress,
        &mut ProgressState {
            hit: &mut app.progress_hit,
            marquee: &mut app.marquee,
        },
    );
    for (hit, _) in &mut app.widget_hits {
        hit.y += first;
    }
    app.progress_hit.y += first;
    finish(f.buffer_mut(), &t, area, area);
}

/// What an overlay's cells hold until something is drawn on them: a sign that
/// no text has.
#[cfg(any(target_os = "linux", test))]
const UNTOUCHED: &str = "\u{fdd0}";

/// The open menu or box, drawn as it is on a whole screen, and the part of the
/// screen it takes up. Cells of it that hold nothing are `None`.
#[cfg(any(target_os = "linux", test))]
pub(crate) struct Over {
    pub at: Rect,
    pub cells: Vec<Option<ratatui::buffer::Cell>>,
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn draw_over(f: &mut Frame, app: &App) -> Option<Over> {
    let t = frame_theme(app);
    let area = f.area();
    for cell in &mut f.buffer_mut().content {
        cell.set_symbol(UNTOUCHED);
    }
    let info = Rect {
        y: area.bottom().saturating_sub(2),
        height: 1.min(area.height),
        ..area
    };
    let mut room = area;
    if matches!(app.overlay, Overlay::Bar { .. }) {
        room.height = info.y;
    }
    crate::app::overlays::draw(f, app, room, info, &t);
    let buf = f.buffer_mut();
    let drawn = |buf: &ratatui::buffer::Buffer, x, y| buf[(x, y)].symbol() != UNTOUCHED;
    let (mut left, mut top, mut right, mut bottom) = (area.right(), area.bottom(), 0, 0);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if drawn(buf, x, y) {
                (left, top) = (left.min(x), top.min(y));
                (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
            }
        }
    }
    if right <= left {
        return None;
    }
    let at = Rect::new(left, top, right - left, bottom - top);
    finish(buf, &t, at, at);
    let buf = &*buf;
    let cells = (at.top()..at.bottom())
        .flat_map(|y| (at.left()..at.right()).map(move |x| (x, y)))
        .map(|(x, y)| drawn(buf, x, y).then(|| buf[(x, y)].clone()))
        .collect();
    Some(Over { at, cells })
}

fn draw_surface(
    f: &mut Frame,
    app: &mut App,
    motion: Option<(&mut crate::motion::Motion, bool)>,
    pictures: Option<&mut crate::display::FramePictures>,
    area: Rect,
    compact: bool,
    fullscreen: bool,
) -> bool {
    let t = frame_theme(app);
    app.screen = (area.width, area.height);
    app.check_focus_mode();
    app.clear_view_rects();
    app.pins.board_hits.borrow_mut().clear();
    app.pins.board_preview.set(Rect::default());

    let nonwriting_view = !app.desk_view.writes();
    let focused = fullscreen || app.focus_mode && !nonwriting_view;
    // The desk draws the bars, and what a click on them does belongs to it.
    let bars = !app.bars_apart;
    if bars {
        app.bar_hits.borrow_mut().clear();
        app.widget_hits.clear();
        app.progress_hit = Rect::default();
    }
    let warning = if focused {
        focus_warning(app, &t)
    } else {
        None
    };
    let [bar, main, info, progress] = Layout::vertical([
        Constraint::Length(u16::from(!focused && bars)),
        Constraint::Min(0),
        Constraint::Length(u16::from(!focused && bars || warning.is_some())),
        Constraint::Length(u16::from(!focused && bars)),
    ])
    .areas(area);
    app.rect_scene = Rect::default();
    app.view_hits.clear();
    app.music_row_hits.clear();
    app.commonplace.side_area = Rect::default();

    let main = if focused {
        app.strip_hits.clear();
        main
    } else {
        app.draw_strip(f, main, &t)
    };
    #[cfg(target_os = "linux")]
    if !nonwriting_view {
        app.big_letters.begin(app.headings);
    }
    if nonwriting_view {
        app.rect_tree = Rect::default();
        app.create_hits.clear();
        match app.desk_view {
            DeskView::Outline => crate::app::outline::draw(f, app, main, &t, false),
            DeskView::Study => crate::app::study::draw(f, app, main, &t),
            DeskView::Read => {
                let visible = matches!(app.overlay, Overlay::None);
                crate::app::read::draw(f, app, main, &t, pictures, visible);
            }
            _ => app.draw_box_view(f, main, &t),
        }
    } else if app.desk_view == DeskView::Second {
        draw_second(f, app, main, &t, pictures);
    } else {
        draw_write(f, app, main, &t, compact, pictures);
    }
    let now = Instant::now();
    if focused {
        app.marquee = None;
        if let Some(warning) = warning {
            f.render_widget(warning, info);
        }
    } else if bars {
        f.render_stateful_widget(InfoBar::from_app(app, &t, now), info, &mut app.widget_hits);
        f.render_stateful_widget(
            ProgressBar::from_app(app, &t, now),
            progress,
            &mut ProgressState {
                hit: &mut app.progress_hit,
                marquee: &mut app.marquee,
            },
        );
    }
    // In focus mode the menu can still appear over the first line of prose.
    let top = if focused
        && bars
        && matches!(
            app.overlay,
            Overlay::Bar { .. }
                | Overlay::Palette {
                    under_bar: true,
                    ..
                }
        ) {
        Rect { height: 1, ..area }
    } else {
        bar
    };
    if !top.is_empty() {
        f.render_stateful_widget(
            TopBar::from_app(app, &t, !focused),
            top,
            &mut *app.bar_hits.borrow_mut(),
        );
    }

    if matches!(app.overlay, Overlay::None) {
        app.caret = None;
    } else if bars || !app.box_over_the_desk() {
        let mut overlay_area = area;
        if matches!(app.overlay, Overlay::Bar { .. }) {
            overlay_area.height = info.y.saturating_sub(overlay_area.y);
        }
        crate::app::overlays::draw(f, app, overlay_area, info, &t);
    }

    let animating = motion.is_some_and(|(motion, graphical)| {
        motion.paint(
            f.buffer_mut(),
            graphical,
            app.deck.state.low_power,
            crate::motion::Highlight::from_overlay(&app.overlay),
            &t,
            now,
        )
    });
    // The top bar uses the selection colour as a ground for its tiles.
    let content = Rect {
        y: area.y.saturating_add(top.height),
        height: area.height.saturating_sub(top.height),
        ..area
    };
    finish(f.buffer_mut(), &t, area, content);
    animating
}

fn draw_write(
    f: &mut Frame,
    app: &mut App,
    main: Rect,
    t: &Theme,
    compact: bool,
    mut pictures: Option<&mut crate::display::FramePictures>,
) {
    #[cfg(target_os = "linux")]
    app.text_pictures.begin();
    app.path_hits = Default::default();
    let edit_area = if app.focus_mode {
        // Focus mode: the prose alone. No tree, clearing or music, and
        // nothing left behind for a click to land on.
        app.rect_tree = Rect::default();
        app.create_hits.clear();
        app.scene_visible = false;
        main
    } else if !compact
        && app.deck.state.current().outline
        && !app.chapter_alone()
        && main.width >= MIN_LEFT + MIN_EDIT
    {
        draw_left(f, app, main, t)
    } else {
        app.rect_tree = Rect::default();
        app.create_hits.clear();
        app.scene_visible = false;
        if app.focus == Focus::Tree {
            app.focus = app.editor_focus();
        }
        main
    };

    let edit_area = crate::app::pins::sidebar(f, app, edit_area, t);
    let edit_area =
        if app.commonplace.side_visible && !app.focus_mode && !compact && edit_area.height >= 12 {
            let split = if edit_area.width >= 75 {
                Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)])
            } else {
                Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)])
            };
            let [write, outline] = split.areas(edit_area);
            app.commonplace.side_area = outline;
            write
        } else {
            app.commonplace.select_side(false);
            edit_area
        };

    // Editable documents have independent contexts. Wide terminals put them
    // side by side; 80x24 remains useful by stacking prose vertically. Hidden
    // views retain their buffers but never receive Tab or mouse input.
    let apart = app.second_apart();
    let secondary = !app.focus_mode
        && !apart
        && app.views.secondary_visible
        && app.view_open(Pane::Secondary).is_some();
    let split = secondary && (edit_area.width >= 72 || edit_area.height >= 12);
    app.views.secondary_room = split || apart;
    app.side_room = !app.focus_mode && !split && edit_area.width >= 70;
    app.rect_codex = Rect::default();
    app.rect_beside = Rect::default();
    if split {
        let percent = app.deck.state.current().secondary_percent;
        let parts = if edit_area.width >= 72 {
            Layout::horizontal([
                Constraint::Percentage(100 - percent),
                Constraint::Percentage(percent),
            ])
            .areas::<2>(edit_area)
        } else {
            Layout::vertical([
                Constraint::Percentage(100 - percent),
                Constraint::Percentage(percent),
            ])
            .areas::<2>(edit_area)
        };
        app.with_editor_view(Pane::Primary, |app| {
            draw_editor(f, app, parts[0], t, pictures.as_deref_mut())
        });
        app.with_editor_view(Pane::Secondary, |app| {
            draw_editor(f, app, parts[1], t, pictures)
        });
    } else {
        if app.focus == Focus::Secondary && !apart {
            app.activate_editor(Pane::Primary);
        }
        if app.side_room && (app.codex.is_some() || app.beside.is_some()) {
            let [ed, side] = Layout::horizontal([Constraint::Min(34), Constraint::Percentage(38)])
                .areas(edit_area);
            app.with_editor_view(Pane::Primary, |app| draw_editor(f, app, ed, t, pictures));
            if app.codex.is_some() {
                draw_codex(f, app, side, t);
            } else {
                draw_beside(f, app, side, t);
            }
        } else if app.page_beside() && app.side_room {
            let [ed, side] = Layout::horizontal([Constraint::Percentage(50); 2]).areas(edit_area);
            app.with_editor_view(Pane::Primary, |app| {
                draw_editor(f, app, ed, t, pictures.as_deref_mut())
            });
            draw_page_beside(f, app, side, t, pictures);
        } else {
            app.with_editor_view(Pane::Primary, |app| {
                draw_editor(f, app, edit_area, t, pictures)
            });
        }
    }
    if matches!(app.focus, Focus::Codex | Focus::Beside) && !app.side_room {
        app.activate_editor(Pane::Primary);
    }
    if !app.commonplace.side_area.is_empty() {
        crate::app::outline::draw(f, app, app.commonplace.side_area, t, true);
    }
}

/// The page beside the text. It follows the cursor.
fn draw_page_beside(
    f: &mut Frame,
    app: &mut App,
    area: Rect,
    t: &Theme,
    pictures: Option<&mut crate::display::FramePictures>,
) {
    let block = pane_block("Page · follows the cursor", false, t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    #[cfg(target_os = "linux")]
    if let Some(pictures) = pictures {
        app.with_editor_view(Pane::Primary, |app| {
            crate::app::page_view::draw(f, app, inner, t, pictures, false)
        });
        return;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (app, pictures);
    let says = Paragraph::new("The page needs the desk.").style(Style::default().fg(t.dim));
    f.render_widget(says, inner);
}

/// The second editor in a tile of its own.
fn draw_second(
    f: &mut Frame,
    app: &mut App,
    main: Rect,
    t: &Theme,
    pictures: Option<&mut crate::display::FramePictures>,
) {
    #[cfg(target_os = "linux")]
    app.text_pictures.begin();
    // Nothing of Write is here for a click to land on.
    app.rect_tree = Rect::default();
    app.rect_codex = Rect::default();
    app.rect_beside = Rect::default();
    app.create_hits.clear();
    app.pins.hits.clear();
    app.scene_visible = false;
    app.views.secondary_room = true;
    if app.view_open(Pane::Secondary).is_some() {
        app.with_editor_view(Pane::Secondary, |app| {
            draw_editor(f, app, main, t, pictures)
        });
        return;
    }
    let block = pane_block("Second editor", true, t);
    let inner = block.inner(main);
    f.render_widget(block, main);
    let hint = Paragraph::new("Press Enter to choose a scene to edit here.")
        .style(Style::default().fg(t.dim))
        .wrap(ratatui::widgets::Wrap { trim: true });
    f.render_widget(hint, inner);
}

/// How far apart two colours must be for words to read on a highlight.
pub(crate) const LEGIBLE: f32 = 3.0;

/// Words on a highlighted row, or on a button, always read. A theme's quiet
/// grey is chosen to sit on the terminal's background, and in many themes it
/// all but vanishes on the selection colour; so does an accent word, in a
/// few. Anything drawn on the selection or the accent that's too close to
/// it is redrawn in the plainest colour that stands out. Done once, on the
/// finished frame, so every list and every box gets it.
pub(crate) fn keep_highlights_legible(buf: &mut ratatui::buffer::Buffer, t: &Theme, area: Rect) {
    use crate::theme::contrast;
    let area = area.intersection(buf.area);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let Some(cell) = buf.cell_mut((x, y)) else {
                continue;
            };
            if (cell.bg != t.sel && cell.bg != t.accent) || cell.symbol().trim().is_empty() {
                continue;
            }
            if contrast(cell.fg, cell.bg).is_none_or(|c| c >= LEGIBLE) {
                continue;
            }
            let bg = cell.bg;
            let best = [
                t.accent_fg(),
                t.text,
                ratatui::style::Color::Rgb(16, 16, 20),
                ratatui::style::Color::Rgb(250, 250, 250),
            ]
            .into_iter()
            .max_by(|a, b| {
                let (a, b) = (contrast(*a, bg), contrast(*b, bg));
                a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
            });
            if let Some(best) = best {
                cell.fg = best;
            }
        }
    }
}

/// Seconds for the Rainbow theme's colours to flow once round the wheel:
/// lively enough to see move, slow enough to write beside.
pub(crate) const RAINBOW_CYCLE: f32 = 12.0;

/// Where the Rainbow theme's spectrum has flowed to by now, in degrees. Taken
/// from the clock, not the frame count, so the speed doesn't depend on how
/// often the screen is drawn.
pub(crate) fn rainbow_phase() -> f32 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t = START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f32();
    (t / RAINBOW_CYCLE).fract() * 360.0
}

/// The Rainbow theme's accent isn't one colour: every cell drawn in it — the
/// focused border, titles, the progress bar, the word count, the open scene —
/// takes its hue from where it sits on screen, a diagonal sweep across the
/// spectrum that flows round the wheel every [`RAINBOW_CYCLE`] seconds
/// (`phase` in degrees, from [`rainbow_phase`]).
pub(crate) fn paint_rainbow(
    buf: &mut ratatui::buffer::Buffer,
    accent: ratatui::style::Color,
    phase: f32,
) {
    let area = buf.area;
    let drift = phase;
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let Some(cell) = buf.cell_mut((x, y)) else {
                continue;
            };
            if cell.fg != accent && cell.bg != accent {
                continue;
            }
            let c = crate::theme::hue(x as f32 * 3.0 + y as f32 * 7.0 + drift);
            if cell.fg == accent {
                cell.fg = c;
            }
            if cell.bg == accent {
                cell.bg = c;
            }
        }
    }
}

/// The left column — tree and clearing — and what's left for writing.
fn draw_left(f: &mut Frame, app: &mut App, main: Rect, t: &Theme) -> Rect {
    let [left, edit_area] = Layout::horizontal([
        Constraint::Length(if app.deck.state.current().outline_width == LEFT_W {
            LEFT_W.min(main.width.saturating_sub(30)).max(MIN_LEFT)
        } else {
            app.deck
                .state
                .current()
                .outline_width
                .min(main.width.saturating_sub(30))
                .max(MIN_LEFT)
        }),
        Constraint::Min(MIN_EDIT),
    ])
    .areas(main);

    // Give up the clearing before the tree gets unusable.
    let (tree_area, scene_area) = if left.height >= SCENE_H + MIN_TREE {
        let [a, b] =
            Layout::vertical([Constraint::Min(MIN_TREE), Constraint::Length(SCENE_H)]).areas(left);
        (a, b)
    } else {
        (left, Rect::default())
    };

    app.scene_visible = scene_area.height > 0;

    draw_tree(f, app, tree_area, t);
    if app.scene_visible {
        // A Music view on screen is music asked for.
        if app.pane_mode == Mode::Music {
            app.music.wake();
        }
        draw_scene(f, app, scene_area, t);
    }
    edit_area
}

/// How a key looks in a popup's footer: lit, so it stands out from what it does.
pub(crate) fn key_style(t: &Theme) -> Style {
    wros_shell::look::key_style(t.into())
}

/// A popup footer like " y delete   esc keep it", its keys lit and the rest dim.
pub(crate) fn hint_line(text: &str, t: &Theme) -> Line<'static> {
    Line::from(hint_spans(text, t))
}

pub(crate) fn hint_spans(text: &str, t: &Theme) -> Vec<Span<'static>> {
    wros_shell::look::hint_spans(text, t.into())
}

pub(crate) fn pane_block<'a>(title: &'a str, focused: bool, t: &Theme) -> Block<'a> {
    wros_shell::look::pane_block(title, focused, t.into())
}

fn draw_tree(f: &mut Frame, app: &mut App, area: Rect, t: &Theme) {
    let focused = app.focus == Focus::Tree;
    // The book's own name heads the tree; Manuscript is a section inside it.
    let book = app.project.meta.title.trim().to_uppercase();
    let block = pane_block(if book.is_empty() { "UNTITLED" } else { &book }, focused, t);
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.rect_tree = inner;

    let height = inner.height as usize;
    // The view follows the highlight when the highlight moves (or the pane
    // changes height), not on every frame: the wheel can look further down
    // the book without the outline snapping back.
    if app.tree_seen != (app.sel, height) {
        app.tree_seen = (app.sel, height);
        if app.sel < app.tree_scroll {
            app.tree_scroll = app.sel;
        } else if height > 0 && app.sel >= app.tree_scroll + height {
            app.tree_scroll = app.sel + 1 - height;
        }
    }
    app.tree_scroll = app
        .tree_scroll
        .min(app.visible.len().saturating_sub(height.max(1)));

    let width = inner.width as usize;
    let mut lines: Vec<Line> = Vec::new();

    for (row, &idx) in app
        .visible
        .iter()
        .enumerate()
        .skip(app.tree_scroll)
        .take(height)
    {
        let n = &app.project.nodes[idx];
        let selected = row == app.sel;

        // ▾ ☺ Characters: a fold arrow for anything that folds, then the
        // thing's symbol, then its name.
        let indent = "  ".repeat(n.depth);
        let fold = match n.kind {
            Kind::Scene => "  ",
            _ if n.expanded => "▾ ",
            _ => "▸ ",
        };
        let open = Some(idx) == app.open;
        let (icon, icon_colour) = match n.kind {
            Kind::Category => (n.area.icon(), area_colour(t, n.area)),
            Kind::Container => ("▰", t.dim),
            Kind::Scene if n.area == Area::Format => (n.area.icon(), area_colour(t, n.area)),
            Kind::Scene if open => ("▮", t.accent),
            Kind::Scene => ("▯", t.dim),
        };

        // Counts are for writing: the manuscript and the notebook, not the
        // paperwork or the trash.
        let counted = n.area == Area::Manuscript || n.area.is_notebook();
        let words = if counted {
            app.project.subtree_words(idx)
        } else {
            0
        };
        // A parked copy or a file Grimoire won't write says so where the
        // count would be: two rows with the same name and different words is
        // exactly how the wrong one gets edited.
        let tag = if let Some(u) = &n.disk.unavailable {
            u.tag
        } else if n.read_only {
            "read-only"
        } else if let Some(of) = &n.copy_of {
            of.source.label()
        } else if n.parked {
            "parked copy"
        } else if n.clash {
            // wren.md beside Wren.md: one file on a Mac, in Box, on Windows
            "name clash"
        } else {
            ""
        };
        let count = if !tag.is_empty() {
            tag.to_string()
        } else if words > 0 {
            thousands(words)
        } else {
            String::new()
        };

        let lead = format!("{indent}{fold}");
        let icon = if app.icons_on {
            format!("{icon} ")
        } else {
            String::new()
        };
        let lead_w = lead.chars().count() + icon.chars().count();
        let room = width.saturating_sub(lead_w + count.chars().count() + 1);
        let title = truncate(&n.title, room.max(1));
        let gap = width
            .saturating_sub(lead_w + title.chars().count())
            .saturating_sub(count.chars().count() + 1)
            .max(1);

        let name_style = match n.kind {
            Kind::Category | Kind::Container => {
                Style::default().fg(t.text).add_modifier(Modifier::BOLD)
            }
            _ if open => Style::default().fg(t.accent),
            _ => Style::default().fg(t.text),
        };
        let dragging_to = app
            .tree_drag
            .is_some_and(|(from, to)| from != to && row == to);
        let base = if dragging_to {
            Style::default()
                .bg(t.sel)
                .add_modifier(Modifier::UNDERLINED)
        } else if selected && focused {
            Style::default().bg(t.sel)
        } else {
            Style::default()
        };

        lines.push(
            Line::from(vec![
                Span::styled(lead, Style::default().fg(t.dim).patch(base)),
                Span::styled(icon, Style::default().fg(icon_colour).patch(base)),
                Span::styled(title, name_style.patch(base)),
                Span::styled(" ".repeat(gap), base),
                Span::styled(
                    count,
                    Style::default()
                        .fg(if tag.is_empty() { t.dim } else { t.warn })
                        .patch(base),
                ),
                Span::styled(" ", base),
            ])
            .style(base),
        );
    }

    f.render_widget(Paragraph::new(lines), inner);
    draw_create_keys(f, app, area, focused, t);
}

/// The create keys, on the tree's bottom edge where the eye already is —
/// "n scene  c chapter  p part". Clicking one does what pressing it would.
fn draw_create_keys(f: &mut Frame, app: &mut App, area: Rect, focused: bool, t: &Theme) {
    app.create_hits.clear();
    if area.height < 3 || area.width < 4 {
        return;
    }
    let row = Rect {
        x: area.x + 1,
        y: area.y + area.height - 1,
        width: area.width - 2,
        height: 1,
    };
    let (key_style, word_style) = if focused {
        (
            Style::default().fg(t.accent).add_modifier(Modifier::BOLD),
            Style::default().fg(t.text),
        )
    } else {
        (Style::default().fg(t.dim), Style::default().fg(t.dim))
    };
    let sel = app.visible.get(app.sel).copied();
    let mut spans = vec![Span::raw(" ")];
    let mut x = row.x + 1;
    let offers = if let Some(n) = sel.map(|i| &app.project.nodes[i]) {
        if n.area == Area::Templates && n.kind == Kind::Scene {
            vec![('f', "fill in a copy".into())]
        } else if n.path == grimoire_core::project::trash_dir(&app.project.root) {
            vec![('d', "empty the Trash".into())]
        } else if sel.is_some_and(|i| app.project.in_trash(i)) {
            vec![('u', "restore".into()), ('d', "delete for good".into())]
        } else {
            create::offers(&app.project, sel)
        }
    } else {
        create::offers(&app.project, sel)
    };
    for (i, (key, word)) in offers.iter().enumerate() {
        let gap = if i > 0 { 2 } else { 0 };
        let width = 2 + word.chars().count() as u16;
        if x + gap + width > row.x + row.width {
            break;
        }
        spans.push(Span::raw(" ".repeat(gap as usize)));
        x += gap;
        spans.push(Span::styled(key.to_string(), key_style));
        spans.push(Span::styled(format!(" {word}"), word_style));
        if let Some(want) = New::from_key(*key) {
            app.create_hits.push((
                Rect {
                    x,
                    y: row.y,
                    width,
                    height: 1,
                },
                want,
            ));
        }
        x += width;
    }
    spans.push(Span::raw(" "));
    f.render_widget(Paragraph::new(Line::from(spans)), row);
}

fn draw_scene(f: &mut Frame, app: &mut App, area: Rect, t: &Theme) {
    if app.pane_mode == Mode::Music {
        draw_music_view(f, app, area, t);
        return;
    }
    // The pane's title says which view you're on, so ←/→ is discoverable without a
    // legend.
    let (label, grid) = match app.pane_mode {
        Mode::Pomodoro => (
            // Idle, the title has room to say where focus mode is.
            if app.pomo.phase == Phase::Idle && app.open.is_some() {
                format!("F2 timer · {}D focus mode", app.mod_label())
            } else {
                app.pomo.label()
            },
            scene::render(
                // A custom theme may borrow any preset's world.
                scene::Scenery::for_theme(t.world()),
                app.pomo.phase,
                app.pomo.progress(),
                app.pomo.phase != Phase::Idle && !app.pomo.running(),
                app.frame,
            ),
        ),
        Mode::Visualizer => crate::viz_view::view(app, t, area.width),
        Mode::Music => unreachable!("drawn by draw_music_view"),
    };

    let focused = app.focus == Focus::Clearing;
    let mut block = pane_block(&label, focused, t);
    // On a beat the frame flashes bloom, and fades back as the beat does.
    if app.pane_mode == Mode::Visualizer && app.viz.beat > 0.0 {
        let base = if focused { t.accent } else { t.border };
        block = block.border_style(Style::default().fg(blend(base, t.bloom, app.viz.beat * 0.5)));
    }
    let inner = block.inner(area);
    app.rect_scene = inner;
    f.render_widget(block, area);

    let night = app.pomo.phase == Phase::Break && app.pane_mode == Mode::Pomodoro;
    let lines: Vec<Line> = grid
        .iter()
        .map(|row| {
            Line::from(
                row.iter()
                    .map(|&(ch, ink)| {
                        let mut style = Style::default().fg(scene_colour(ink, t, night));
                        if let Ink::Lit(_, on) = ink {
                            style = style.bg(on);
                        }
                        Span::styled(ch.to_string(), style)
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .collect();

    f.render_widget(Paragraph::new(lines), inner);
    draw_view_switch(f, app, area, focused, t);
}

/// The colour of one cell of the Pomodoro or the Visualizer: every world is
/// drawn in roles, so each theme paints it in its own palette.
pub(crate) fn scene_colour(ink: Ink, t: &Theme, night: bool) -> ratatui::style::Color {
    let lit = |v: u8| v as f32 / 255.0;
    match ink {
        Ink::Sky => t.border,
        Ink::Star => {
            if night {
                t.moon
            } else {
                t.dim
            }
        }
        Ink::Sun => t.sun,
        Ink::Moon => t.moon,
        Ink::Tree => t.foliage,
        Ink::Trunk => t.bark,
        Ink::Creature => t.text,
        Ink::Flower => t.bloom,
        Ink::Ground => t.turf,
        Ink::Water => blend(t.moon, t.border, 0.45),
        Ink::Foam => blend(t.text, t.moon, 0.35),
        Ink::Stone => blend(t.dim, t.border, 0.25),
        Ink::Snow => t.text,
        Ink::Light => t.sun,
        Ink::Glow(v) => blend(t.foliage, t.bloom, lit(v)),
        // Red outside to violet in, from whatever the theme calls warm,
        // sun, green, sky and flower — so any palette makes a rainbow.
        Ink::Band { n, faint, glint } => {
            let c = match n {
                0 => t.warn,
                1 => blend(t.warn, t.sun, 0.5),
                2 => t.sun,
                3 => t.foliage,
                _ => blend(t.moon, t.bloom, 0.4),
            };
            let c = if glint { blend(c, t.text, 0.55) } else { c };
            if faint { blend(c, t.border, 0.6) } else { c }
        }
        Ink::Accent => t.accent,
        Ink::Warn => t.warn,
        Ink::Cloud => blend(t.text, t.border, 0.55),
        Ink::Sand => blend(t.sun, t.bark, 0.5),
        Ink::Trail => t.accent,
        Ink::Dim => t.dim,
        // The Visualizer picks its colours itself (crate::viz_view).
        Ink::Paint(c) | Ink::Lit(c, _) => c,
    }
}

/// The view switcher, on the scene pane's bottom edge: "◂ pomodoro
/// visualizer ▸", the current view lit. It says ←/→ has somewhere to go, and
/// clicking a name or an arrow goes there.
fn draw_view_switch(f: &mut Frame, app: &mut App, area: Rect, focused: bool, t: &Theme) {
    if area.height < 3 || area.width < 4 {
        return;
    }
    let row = Rect {
        x: area.x + 1,
        y: area.y + area.height - 1,
        width: area.width - 2,
        height: 1,
    };
    let (items, spans) = view_switch(app.pane_mode, row.width);
    let arrow = Style::default().fg(if focused { t.accent } else { t.dim });
    let lit = Style::default()
        .fg(if focused { t.accent } else { t.text })
        .add_modifier(Modifier::BOLD);
    let styled: Vec<Span> = spans
        .into_iter()
        .map(|(text, kind)| match kind {
            Piece::Arrow => Span::styled(text, arrow),
            Piece::Current => Span::styled(text, lit),
            Piece::Other => Span::styled(text, Style::default().fg(t.dim)),
            Piece::Gap => Span::raw(text),
            Piece::Rule => Span::styled(
                text,
                Style::default().fg(if focused { t.accent } else { t.border }),
            ),
        })
        .collect();
    for (x, width, mode) in items {
        app.view_hits.push((
            Rect {
                x: row.x + x,
                y: row.y,
                width,
                height: 1,
            },
            mode,
        ));
    }
    f.render_widget(Paragraph::new(Line::from(styled)), row);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    Arrow,
    Current,
    Other,
    Gap,
    /// The pane's own border line, carried on either side of a centred
    /// switcher.
    Rule,
}

/// Lay out the switcher in `width` cells: the pieces to draw, and each
/// clickable one's (offset, width, view). Names drop from the right before
/// they'd run into the corner; the arrows always stay.
/// Clickable (offset, width, view) spans, and the labelled pieces to draw.
type Switcher = (Vec<(u16, u16, Mode)>, Vec<(String, Piece)>);

fn view_switch(current: Mode, width: u16) -> Switcher {
    let mut hits = vec![(0, 1, current.prev())];
    let mut spans = vec![("◂".to_string(), Piece::Arrow)];
    let mut x = 1u16;
    // Every name, a space before each, and " ▸".
    let all: u16 = Mode::ALL
        .iter()
        .map(|m| 1 + m.name().chars().count() as u16)
        .sum::<u16>()
        + 3;
    if all > width {
        // Too narrow for every name: the current one, and a dot for each view
        // ("◂ music · · ● ▸"), so the others still read as somewhere to go.
        let name = current.name();
        let w = name.chars().count() as u16;
        let dots = 2 * Mode::ALL.len() as u16;
        if x + 1 + w + dots + 2 <= width {
            spans.push((" ".into(), Piece::Gap));
            spans.push((name.into(), Piece::Current));
            hits.push((x + 1, w, current));
            x += 1 + w;
            for mode in Mode::ALL {
                spans.push((" ".into(), Piece::Gap));
                let (dot, kind) = if mode == current {
                    ("●", Piece::Current)
                } else {
                    ("·", Piece::Other)
                };
                spans.push((dot.into(), kind));
                hits.push((x + 1, 1, mode));
                x += 2;
            }
        }
    } else {
        for mode in Mode::ALL {
            let w = mode.name().chars().count() as u16;
            spans.push((" ".into(), Piece::Gap));
            let kind = if mode == current {
                Piece::Current
            } else {
                Piece::Other
            };
            spans.push((mode.name().into(), kind));
            hits.push((x + 1, w, mode));
            x += 1 + w;
        }
    }
    if x + 2 <= width {
        spans.push((" ".into(), Piece::Gap));
        spans.push(("▸".into(), Piece::Arrow));
        hits.push((x + 1, 1, current.next()));
        x += 2;
    }
    // Room to spare: centre the switcher on the edge, so it reads as a control
    // rather than a caption.
    let pad = width.saturating_sub(x) / 2;
    if pad > 0 {
        spans.insert(0, ("─".repeat(pad as usize), Piece::Rule));
        for h in &mut hits {
            h.0 += pad;
        }
    }
    (hits, spans)
}

/// A section's symbol colour. The manuscript takes the accent; the notebook
/// grows in foliage; the book's paperwork is sun; the trash stays dim.
fn area_colour(t: &Theme, a: Area) -> ratatui::style::Color {
    match a {
        Area::Manuscript => t.accent,
        Area::Characters | Area::Places | Area::Notes | Area::Research => t.foliage,
        Area::Format | Area::FrontMatter | Area::BackMatter | Area::Templates => t.sun,
        Area::Trash => t.dim,
    }
}

/// Mix two truecolour colours, `f` of the way from `a` to `b`. Anything that
/// isn't RGB just switches over halfway.
pub(crate) fn blend(
    a: ratatui::style::Color,
    b: ratatui::style::Color,
    f: f32,
) -> ratatui::style::Color {
    use ratatui::style::Color;
    let f = f.clamp(0.0, 1.0);
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let mix = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * f).round() as u8;
            Color::Rgb(mix(r1, r2), mix(g1, g2), mix(b1, b2))
        }
        _ if f < 0.5 => a,
        _ => b,
    }
}

/// A spectrum bar's colour at height `h`, 0 at the roots to 255 at the tip:
/// the theme's foliage, up through its accent and sun, to bloom at the very
/// top. Drawn from the theme, so every palette gets its own.
pub(crate) fn bar_colour(t: &Theme, h: u8) -> ratatui::style::Color {
    let x = h as f32 / 255.0;
    // The rainbow's bars climb the spectrum itself: red at the roots, violet
    // at the tips.
    if t.is_rainbow() {
        return crate::theme::hue(x * 280.0);
    }
    let stops = [
        (0.0, t.foliage),
        (0.4, t.accent),
        (0.75, t.sun),
        (1.0, t.bloom),
    ];
    for w in stops.windows(2) {
        let ((a, from), (b, to)) = (w[0], w[1]);
        if x <= b {
            return blend(from, to, (x - a) / (b - a));
        }
    }
    t.bloom
}

/// The clearing's Music view (crate::music_view), with the switcher on its edge.
fn draw_music_view(f: &mut Frame, app: &mut App, area: Rect, t: &Theme) {
    let focused = app.focus == Focus::Clearing;
    let inner = pane_block("", focused, t).inner(area);
    let (title, lines, hits) = crate::music_view::view(app, t, inner.width, inner.height, focused);
    let block = pane_block(&title, focused, t);
    app.rect_scene = inner;
    f.render_widget(block, area);
    for (line, row) in hits {
        app.music_row_hits.push((
            Rect {
                x: inner.x,
                y: inner.y + line,
                width: inner.width,
                height: 1,
            },
            row,
        ));
    }
    f.render_widget(Paragraph::new(lines), inner);
    draw_view_switch(f, app, area, focused, t);
}

/// A word a check marked: underlined in `colour`. Where the terminal has no
/// underline colours (the Linux console), the word itself takes the colour.
fn marked(st: Style, colour: ratatui::style::Color, underline_colour: bool) -> Style {
    let st = st.add_modifier(Modifier::UNDERLINED);
    if underline_colour {
        st.underline_color(colour)
    } else {
        st.fg(colour)
    }
}

fn draw_editor(
    f: &mut Frame,
    app: &mut App,
    area: Rect,
    t: &Theme,
    mut pictures: Option<&mut crate::display::FramePictures>,
) {
    let focused = app.view_is_focused() && !app.desk_accepts_input();
    let alone = app.chapter_alone() && app.views.active == Pane::Primary;
    let mut title = app.open_title();
    if app.views.active == Pane::Secondary {
        title = format!("Secondary · {title}");
    }
    if let Some((words, target)) = app.scene_target() {
        title = format!("{title} · {} / {}", thousands(words), thousands(target));
    }
    let mut block = if app.focus_mode {
        // Focus mode draws the page, not a pane: no frame, no title.
        Block::default().padding(Padding::horizontal(2))
    } else if alone {
        // No frame either: the line above it says where you are.
        Block::default().padding(Padding::new(2, 2, 2, 0))
    } else {
        pane_block(&title, focused, t).padding(Padding::new(2, 2, 0, 0))
    };
    if let Some(bg) = t.bg {
        block = block.style(Style::default().bg(bg));
    }
    let inner = block.inner(area);
    app.rect_prose = area;
    f.render_widget(block, area);
    if alone {
        let line = Rect {
            x: inner.x,
            width: inner.width,
            height: 1.min(area.height),
            ..area
        };
        app.draw_path(f, line, t);
    }

    // Prose is set in a column no wider than the line width, centred.
    let col = prose_column(inner, app.line_width);
    app.rect_editor = col;
    app.edit_width = col.width as usize;
    app.edit_height = col.height as usize;

    if app.open.is_none() {
        let empty_manuscript = !app
            .project
            .nodes
            .iter()
            .any(|n| n.in_manuscript && n.kind == Kind::Scene);
        let hint = vec![
            Line::from(""),
            Line::from(Span::styled(
                if empty_manuscript {
                    "Esc › Project › New scene… starts a scene."
                } else if app.rect_tree.is_empty() {
                    "Press Ctrl-K and type a scene's name to open it."
                } else {
                    "Select a scene on the left and press Enter."
                },
                Style::default().fg(t.dim),
            )),
        ];
        f.render_widget(
            Paragraph::new(hint).wrap(ratatui::widgets::Wrap { trim: true }),
            inner,
        );
        return;
    }

    app.look_up_cite_names();
    #[cfg(target_os = "linux")]
    if app.page_view.on
        && app.views.active == Pane::Primary
        && let Some(pictures) = pictures.as_deref_mut()
        && crate::app::page_view::draw(f, app, inner, t, pictures, focused)
    {
        return;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = pictures;
    #[cfg(target_os = "linux")]
    app.fit_pictures(pictures.is_some());
    let rows = app.editor.layout(app.edit_width);
    app.follow_caret(&rows);

    // Each row is painted in layers, char by char, then merged into runs:
    // find matches, then the selection on top.
    let find = match &app.overlay {
        Overlay::Find { query, .. } if !query.is_empty() => Some(query.as_str()),
        _ => None,
    };
    let check_spans = app.check_line_spans();
    let match_bg = blend(t.border, t.sun, 0.45);
    let mut line_matches: std::collections::HashMap<usize, Vec<(usize, usize)>> =
        std::collections::HashMap::new();
    let mut line_spelling: std::collections::HashMap<usize, Vec<(usize, usize)>> =
        std::collections::HashMap::new();
    let mut line_names: std::collections::HashMap<usize, Vec<(usize, usize, usize)>> =
        std::collections::HashMap::new();
    // Notes and TKs, which may run across lines, and echoing words when on.
    let marks = grimoire_core::notes::line_spans(&app.editor.lines);
    let echoes = if app.echo_on {
        grimoire_core::revision::echoes(&app.editor.lines, &app.echo_skip())
    } else {
        Vec::new()
    };
    let echo_bg = blend(t.border, t.moon, 0.35);
    let mut faces: std::collections::HashMap<usize, grimoire_core::clean::Line> =
        std::collections::HashMap::new();
    // Headings in big letters: their row, and what they say.
    let mut big: Vec<BigRow> = Vec::new();
    // The pictures in the text: the first row of each, and its line.
    let mut framed: Vec<(usize, usize)> = Vec::new();
    // One whose lower part is all that shows is drawn too.
    let first_row = match rows.get(app.editor.scroll) {
        Some(r) => (app.editor.scroll).saturating_sub(usize::from(r.lower)),
        _ => app.editor.scroll,
    };
    let visible: Vec<Line> = rows
        .iter()
        .enumerate()
        .skip(first_row)
        .take(app.edit_height + app.editor.scroll - first_row)
        .map(|(at, &r)| {
            if r.lower > 0 {
                if r.lower == 1 {
                    framed.push((at, r.line));
                }
                return Line::default();
            }
            let plain = Style::default().fg(t.text);
            let chars: Vec<char> = app.editor.lines[r.line]
                .chars()
                .skip(r.start)
                .take(r.end - r.start)
                .collect();
            let face = faces
                .entry(r.line)
                .or_insert_with(|| app.editor.face(r.line));
            let first = face.cells.partition_point(|c| c.from < r.start);
            let last = face.slot(r.end).max(first);
            let mut styles = vec![plain; chars.len()];
            let block = app.editor.paragraph_at(r.line);
            for cell in &face.cells[first..last] {
                let st = cell_style(plain, block, cell, t);
                for c in cell.from.max(r.start)..cell.to.min(r.end) {
                    styles[c - r.start] = st;
                }
            }
            let mut paint = |from: usize, to: usize, f: &dyn Fn(Style) -> Style| {
                for c in from.max(r.start)..to.min(r.end) {
                    styles[c - r.start] = f(styles[c - r.start]);
                }
            };
            // Notebook names in the accent colour.
            let names = line_names.entry(r.line).or_insert_with(|| {
                grimoire_core::codex::spans(&app.editor.lines[r.line], &app.codex_index)
            });
            for &(s, e, _) in names.iter() {
                paint(s, e, &|st| st.fg(t.accent));
            }
            // Notes to yourself, quiet; TKs, gaps to come back to, in the sun.
            for &(s, e, kind) in &marks[r.line] {
                match kind {
                    grimoire_core::notes::MarkKind::Note => {
                        paint(s, e, &|st| st.fg(t.dim).add_modifier(Modifier::ITALIC))
                    }
                    grimoire_core::notes::MarkKind::Tk => {
                        paint(s, e, &|st| st.fg(t.sun).add_modifier(Modifier::BOLD))
                    }
                }
            }
            if let Some(ec) = echoes.get(r.line) {
                for &(s, e) in ec {
                    paint(s, e, &|st| st.bg(echo_bg));
                }
            }
            if let Some(q) = find {
                let hits = line_matches
                    .entry(r.line)
                    .or_insert_with(|| app.editor.find_in_line(r.line, q, app.find_opts));
                for &(s, e) in hits.iter() {
                    paint(s, e, &|st| st.bg(match_bg));
                }
            }
            // Current-revision grammar is a separate, quieter underline.
            // Scalar columns came from checked original body byte spans once
            // per prose view. Spelling retains its own layer and dictionary.
            if let Some(spans) = check_spans.get(&r.line) {
                for &(s, e) in spans {
                    paint(s, e, &|st| marked(st, t.moon, !app.linux_console));
                }
            }
            // Misspellings: a warn-coloured underline, never on the word being typed.
            if app.spell_on {
                let bad = line_spelling.entry(r.line).or_insert_with(|| {
                    App::misspellings_outside_marks(app.misspellings(r.line), &marks[r.line])
                });
                for &(s, e) in bad.iter() {
                    paint(s, e, &|st| marked(st, t.warn, !app.linux_console));
                }
            }
            if let Some((from, to)) = app.editor.row_selection(r) {
                paint(from, to, &|st| {
                    st.bg(t.sel)
                        .fg(if find.is_some() { t.accent } else { t.text })
                });
            }
            // What a list or a quotation begins with stands in the empty
            // columns before the words.
            let mut spans: Vec<Span> = Vec::new();
            let under = rows.get(at + 1).is_some_and(|r| r.lower > 0);
            if under && matches!(block, grimoire_core::clean::Block::Heading(_)) {
                let mut row = BigRow {
                    at,
                    line: r.line,
                    pad: r.pad,
                    said: Vec::new(),
                    edges: Vec::new(),
                };
                for (i, cell) in face.cells[first..last].iter().enumerate() {
                    let st = styles.get(cell.to.saturating_sub(1 + r.start));
                    let said = app.editor.said(r.line, cell);
                    let said = said.unwrap_or_else(|| cell.c.to_string());
                    row.said.push((said, st.copied().unwrap_or(plain)));
                    row.edges.push(face.place(first + i));
                }
                row.edges.push(if last == face.cells.len() {
                    face.end()
                } else {
                    face.place(last)
                });
                big.push(row);
                return Line::default();
            }
            let sign = face.block.shown();
            let has_sign = r.start == 0 || face.block == grimoire_core::clean::Block::Quote;
            let room = r.pad.saturating_sub(crate::text::width(&sign));
            if has_sign && !sign.is_empty() && crate::text::width(&sign) <= r.pad {
                spans.push(Span::raw(" ".repeat(room)));
                spans.push(Span::styled(sign, Style::default().fg(t.dim)));
            } else if r.pad > 0 {
                spans.push(Span::raw(" ".repeat(r.pad)));
            }
            let mut run = String::new();
            let mut run_style = plain;
            for cell in &face.cells[first..last] {
                // The backslash before a letter is never what was marked.
                let st = styles
                    .get(cell.to.saturating_sub(1 + r.start))
                    .copied()
                    .unwrap_or(plain);
                if st != run_style && !run.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut run), run_style));
                }
                run_style = st;
                match app.editor.said(r.line, cell) {
                    Some(said) => run.push_str(&said),
                    None => run.push(cell.c),
                }
            }
            if !run.is_empty() {
                spans.push(Span::styled(run, run_style));
            }
            Line::from(spans)
        })
        .collect();

    // An empty scene shows where the words go. It is only drawn, never
    // part of the text, and the first keystroke replaces it.
    let empty = app.editor.lines.len() == 1 && app.editor.lines[0].is_empty();
    let visible: Vec<Line> = visible
        .into_iter()
        .skip(app.editor.scroll - first_row)
        .collect();
    if empty {
        let cue = if focused {
            "Start writing · Esc for the menu"
        } else {
            "Tab or click to write · Esc for the menu"
        };
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate(cue, col.width as usize),
                Style::default().fg(t.dim).add_modifier(Modifier::ITALIC),
            ))),
            col,
        );
    } else {
        f.render_widget(Paragraph::new(visible), col);
    }

    #[cfg(target_os = "linux")]
    if let Some(pictures) = pictures.as_deref_mut() {
        for (row, line) in framed {
            app.draw_picture(pictures, col, row, line);
        }
    }
    #[cfg(not(target_os = "linux"))]
    drop(framed);

    if focused && matches!(app.overlay, Overlay::None) {
        let (r, c) = app.editor.cursor_vis(&rows);
        let in_big = big.iter().any(|b| b.at == r);
        let in_big = in_big && draw_big(f, app, col, &big, t, pictures.as_deref_mut(), Some(r));
        if !in_big && r >= app.editor.scroll && r < app.editor.scroll + app.edit_height {
            let x = col.x + c.min(app.edit_width.saturating_sub(1)) as u16;
            let y = col.y + (r - app.editor.scroll) as u16;
            f.set_cursor_position((x, y));
        }
        if in_big || big.is_empty() {
            return;
        }
    }
    draw_big(f, app, col, &big, t, pictures, None);
}

/// A row of a heading in big letters.
struct BigRow {
    /// Its number among the rows, and the line it is of.
    at: usize,
    line: usize,
    pad: usize,
    said: Vec<(String, Style)>,
    /// Where in the line the cursor can stand: before each, and at the end.
    edges: Vec<usize>,
}

/// Draw the big headings, and the cursor if it is in row `caret`. True: it is,
/// and it was.
fn draw_big(
    f: &mut Frame,
    app: &mut App,
    col: Rect,
    big: &[BigRow],
    t: &Theme,
    pictures: Option<&mut crate::display::FramePictures>,
    caret: Option<usize>,
) -> bool {
    let over = app.overlay != Overlay::None && !(app.bars_apart && app.box_over_the_desk());
    #[cfg(target_os = "linux")]
    if let Some(pictures) = pictures.filter(|_| !over) {
        let mut in_big = false;
        for row in big {
            let y = row.at as i32 - app.editor.scroll as i32;
            let pad = row.pad.min(usize::from(col.width)) as u16;
            let shown = |y: i32| (0..i32::from(col.height)).contains(&y);
            let first = y.max(0) as u16;
            let area = Rect {
                x: col.x + pad,
                y: col.y + first,
                width: col.width - pad,
                height: (u16::from(shown(y)) + u16::from(shown(y + 1))).min(col.height),
            };
            let top = (i32::from(col.y) + y) * 16;
            let along = app
                .big_letters
                .draw(pictures, area, col, top, row.line, &row.said, &row.edges);
            if caret == Some(row.at) {
                let here = row.edges.partition_point(|&e| e < app.editor.cx);
                let x = along[here.min(along.len() - 1)];
                let [r, g, b] = match t.accent {
                    ratatui::style::Color::Rgb(r, g, b) => [r, g, b],
                    _ => [220; 3],
                };
                pictures.push(wros_wayland::image::Placement::tint(
                    i32::from(area.x) * 8 + x,
                    top,
                    2,
                    32,
                    [r, g, b, 255],
                    col,
                ));
                in_big = true;
            }
        }
        return in_big;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = pictures;
    // No pictures here: the letters stand as far apart as the big ones would.
    use grimoire_core::unicode_segmentation::UnicodeSegmentation;
    let _ = (t, over);
    for row in big {
        let Some(y) = row.at.checked_sub(app.editor.scroll) else {
            continue;
        };
        if y >= usize::from(col.height) {
            continue;
        }
        let mut spans = vec![Span::raw(" ".repeat(row.pad))];
        let mut text = String::new();
        let ends: Vec<_> = row
            .said
            .iter()
            .map(|(said, style)| {
                text.push_str(said);
                (text.len(), *style)
            })
            .collect();
        let mut span = 0;
        for (start, grapheme) in text.grapheme_indices(true) {
            while ends[span].0 <= start {
                span += 1;
            }
            let gap = " ".repeat(crate::text::width(grapheme));
            spans.push(Span::styled(format!("{grapheme}{gap}"), ends[span].1));
        }
        let area = Rect {
            y: col.y + y as u16,
            height: 1,
            ..col
        };
        f.render_widget(Paragraph::new(Line::from(spans)), area);
    }
    false
}

/// What a letter on the page looks like before anything is marked on it.
fn cell_style(
    plain: Style,
    block: grimoire_core::clean::Block,
    cell: &grimoire_core::clean::Cell,
    t: &Theme,
) -> Style {
    use grimoire_core::clean::{BOLD, Block, ITALIC, Kind};
    let mut st = plain;
    if matches!(block, Block::Heading(_)) {
        st = st.fg(t.accent).add_modifier(Modifier::BOLD);
    }
    if cell.look[ITALIC] {
        st = st.add_modifier(Modifier::ITALIC);
    }
    if cell.look[BOLD] {
        st = st.add_modifier(Modifier::BOLD);
    }
    match cell.kind {
        Kind::Footnote => st.fg(t.accent),
        Kind::Link => st.add_modifier(Modifier::UNDERLINED),
        Kind::Picture | Kind::Cite => st.fg(t.dim),
        Kind::Word | Kind::Note => st,
    }
}

/// The column prose is set in: `width` wide at most (0: all of it),
/// centred in `inner`.
fn prose_column(inner: Rect, width: usize) -> Rect {
    let w = match width {
        0 => inner.width,
        w => inner.width.min(w.min(u16::MAX as usize) as u16),
    };
    Rect {
        x: inner.x + (inner.width - w) / 2,
        width: w,
        ..inner
    }
}

/// Another scene, read-only, beside the one being written.
fn draw_beside(f: &mut Frame, app: &mut App, area: Rect, t: &Theme) {
    let Some(i) = app.beside_node() else {
        // Moved or deleted since it was opened.
        app.close_beside();
        return;
    };
    let focused = app.focus == Focus::Beside;
    let n = &app.project.nodes[i];
    let title = format!("{} · read-only", n.title);
    let block = pane_block(&title, focused, t).padding(Padding::new(1, 1, 0, 0));
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.rect_beside = area;

    let w = inner.width as usize;
    let mut lines: Vec<Line> = Vec::new();
    for para in n.body.split('\n') {
        if para.trim().is_empty() {
            lines.push(Line::from(""));
            continue;
        }
        for l in wrap_words(para, w) {
            lines.push(Line::from(Span::styled(l, Style::default().fg(t.text))));
        }
    }
    if n.body.trim().is_empty() {
        lines = vec![Line::from(Span::styled(
            "Nothing written here yet.",
            Style::default().fg(t.dim),
        ))];
    }
    let max = lines.len().saturating_sub(inner.height as usize);
    let Some(pane) = &mut app.beside else { return };
    pane.scroll = pane.scroll.min(max);
    let scroll = pane.scroll;
    f.render_widget(
        Paragraph::new(lines.into_iter().skip(scroll).collect::<Vec<_>>()),
        inner,
    );
}

fn draw_codex(f: &mut Frame, app: &mut App, area: Rect, t: &Theme) {
    let Some(pane) = &app.codex else { return };
    let focused = app.focus == Focus::Codex;
    let title = if pane.entry.section.is_empty() {
        pane.entry.title.clone()
    } else {
        format!("{} · {}", pane.entry.title, pane.entry.section)
    };
    let block = pane_block(&title, focused, t).padding(Padding::new(1, 1, 0, 0));
    let inner = block.inner(area);
    f.render_widget(block, area);
    app.rect_codex = inner;
    let Some(pane) = &app.codex else { return };
    let dim = Style::default().fg(t.dim);
    let w = inner.width as usize;

    // The appearances list takes the bottom; the note fills the rest.
    let (list_area, visible) = pane.appearances_layout(inner);
    let note_area = Rect {
        height: inner.height - list_area.height,
        ..inner
    };

    let body = app
        .project
        .nodes
        .iter()
        .find(|n| n.path == pane.entry.note)
        .map(|n| n.body.clone())
        .unwrap_or_default();
    let mut note: Vec<Line> = Vec::new();
    for para in body.split('\n') {
        if para.trim().is_empty() {
            note.push(Line::from(""));
            continue;
        }
        for l in wrap_words(para, w) {
            note.push(Line::from(Span::styled(l, Style::default().fg(t.text))));
        }
    }
    let scroll = pane.scroll.min(note.len().saturating_sub(1));
    f.render_widget(
        Paragraph::new(note.into_iter().skip(scroll).collect::<Vec<_>>()),
        note_area,
    );

    let mut list = vec![Line::from(Span::styled(
        match pane.appears.len() {
            0 => "Not in the manuscript yet".to_string(),
            1 => "Appears in 1 scene".to_string(),
            n => format!("Appears in {n} scenes"),
        },
        Style::default().fg(t.accent),
    ))];
    let open_path = app.open.map(|i| app.project.nodes[i].path.clone());
    for i in visible {
        let a = &pane.appears[i];
        let here = open_path.as_ref() == Some(&a.scene);
        let on = focused && i == pane.sel;
        let count = format!(" ×{}", a.count);
        let place = truncate(&a.place, w.saturating_sub(count.chars().count() + 2));
        let row = Line::from(vec![
            Span::styled(if here { "● " } else { "  " }, Style::default().fg(t.sun)),
            Span::styled(
                place,
                Style::default().fg(if on { t.accent } else { t.text }),
            ),
            Span::styled(count, dim),
        ]);
        list.push(if on {
            row.style(Style::default().bg(t.sel))
        } else {
            row
        });
    }
    f.render_widget(Paragraph::new(list), list_area);
}

pub(crate) fn info_separator(console: bool) -> &'static str {
    if console { " | " } else { " · " }
}

pub(crate) fn breadcrumb_separator(console: bool) -> &'static str {
    if console { " > " } else { " › " }
}

// ── overlays ─────────────────────────────────────────────────────────

pub(crate) fn centred(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

/// Greedy word wrap for short card text.
pub(crate) fn wrap_words(s: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        let need = if cur.is_empty() {
            word.chars().count()
        } else {
            cur.chars().count() + 1 + word.chars().count()
        };
        if need > width && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out.into_iter().map(|l| truncate(&l, width)).collect()
}

pub(crate) fn truncate(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        return s.to_string();
    }
    let mut out: String = s.chars().take(w.saturating_sub(1)).collect();
    out.push('…');
    out
}

pub(crate) fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kept version reads against now, never as a loss: "6 fewer" looked
    /// like six words had gone missing.

    #[test]
    fn a_wide_switcher_names_all_three_views() {
        let (hits, spans) = view_switch(Mode::Visualizer, 40);
        let text: String = spans.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(
            text.trim_start_matches('─'),
            "◂ pomodoro visualizer music ▸"
        );
        assert!(text.chars().count() as u16 <= 40);
        let pad = text.chars().take_while(|c| *c == '─').count() as u16;
        let lit: Vec<&str> = spans
            .iter()
            .filter(|(_, k)| *k == Piece::Current)
            .map(|(s, _)| s.as_str())
            .collect();
        assert_eq!(lit, ["visualizer"]);
        // Arrows step from the current view; each name goes to itself.
        let at = |x: u16| {
            hits.iter()
                .find(|(o, w, _)| x >= *o && x < o + w)
                .map(|h| h.2)
        };
        assert_eq!(at(pad), Some(Mode::Pomodoro), "◂");
        assert_eq!(at(pad + 2), Some(Mode::Pomodoro), "pomodoro");
        assert_eq!(at(pad + 11), Some(Mode::Visualizer), "visualizer");
        assert_eq!(at(pad + 22), Some(Mode::Music), "music");
        assert_eq!(at(pad + 28), Some(Mode::Music), "▸");
        assert_eq!(at(pad + 1), None);
    }

    #[test]
    fn inside_the_clearing_the_switcher_shows_the_view_and_a_dot_for_each() {
        let inner = LEFT_W - 2;
        let (hits, spans) = view_switch(Mode::Music, inner);
        let text: String = spans.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(text.trim_start_matches('─'), "◂ music · · ● ▸");
        assert!(text.chars().count() as u16 <= inner);
        let pad = text.chars().take_while(|c| *c == '─').count() as u16;
        let at = |x: u16| {
            hits.iter()
                .find(|(o, w, _)| x >= *o && x < o + w)
                .map(|h| h.2)
        };
        assert_eq!(at(pad), Some(Mode::Visualizer), "◂");
        assert_eq!(at(pad + 8), Some(Mode::Pomodoro), "first dot");
        assert_eq!(at(pad + 12), Some(Mode::Music), "lit dot");
        assert_eq!(at(pad + 14), Some(Mode::Pomodoro), "▸");
    }

    #[test]
    fn a_very_narrow_switcher_keeps_its_arrows() {
        let (_, spans) = view_switch(Mode::Pomodoro, 8);
        let text: String = spans.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(text.trim_start_matches('─'), "◂ ▸");
    }
}
