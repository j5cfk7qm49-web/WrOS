//! The page a new writer meets first: a quiet picture, and the ways in. It
//! lies over a desk that's ready, with a project already made, so nothing has
//! to be answered. Only its own few keys are its own. Any other closes it and
//! does what it always does.

use super::*;
use crate::app::click::Hit;
use crate::hint;
use crate::scene::{self, Cell, Ink, Phase, Scenery};
use crate::text::width;
use crate::ui::blend;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Color;

/// A way in: what it's called, and what it comes to.
struct Way {
    name: &'static str,
    about: &'static str,
    go: fn(&mut App),
}

/// The ways in. The ones after the gap are the quieter ones.
const WAYS: [Way; 5] = [
    Way {
        name: "Start writing",
        about: "A project is ready behind this page, open at its first \
                scene. It saves itself as you go.",
        go: |app| app.focus = app.editor_focus(),
    },
    Way {
        name: "Start a new project",
        about: "Give it a name and pick a shape: a novel, poems, an \
                essay and so on. All of it can change.",
        go: |app| app.run_action(Action::NewBook),
    },
    Way {
        name: "Bring in work you have",
        about: "A draft or a whole project, from this laptop, a USB \
                stick or Google Drive. Yours isn't touched.",
        go: App::open_import,
    },
    Way {
        name: "Open another project",
        about: "Your projects, the ones you opened last first.",
        go: |app| app.run_action(Action::OpenBook),
    },
    Way {
        name: "Take the tour",
        about: "Short lessons, with a project to try things in that \
                isn't yours to spoil.",
        go: |app| app.run_action(Action::Tutorial),
    },
];

/// Where the quieter ways start.
const QUIETER: usize = 3;

/// As wide as the words under the picture get.
const COLUMN: u16 = 52;

/// The name over the door, in the logo's four boxes.
const NAME: [&str; 3] = [
    "┌───┬───┬───┬───┐",
    "│ W │ r │ O │ S │",
    "└───┴───┴───┴───┘",
];

const SAYS: &str = "A quiet place to write.";
const PROMISE: &str = "What you write is kept here, in plain files.";

/// How long the world above takes to grow, in frames of the desk.
const GROWN: f64 = 70.0;

impl App {
    /// Show the page over the desk.
    pub(crate) fn open_welcome(&mut self) {
        self.overlay = Overlay::Welcome { sel: 0 };
    }

    /// Say hello on the very first start. A live stick asks about installing
    /// first, and the page follows the answer.
    pub(crate) fn greet(&mut self) {
        if self.overlay == Overlay::None {
            self.open_welcome();
        } else {
            self.deck.greeting_waits = true;
        }
    }

    /// Before a key goes anywhere: one that isn't the page's own closes it,
    /// and goes on to do what it does on the desk.
    pub(crate) fn welcome_steps_aside(&mut self, key: &KeyEvent) {
        let own = matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Enter | KeyCode::F(1)
        ) && key.modifiers.is_empty();
        if matches!(self.overlay, Overlay::Welcome { .. }) && !own {
            self.overlay = Overlay::None;
        }
    }

    pub(super) fn on_welcome_key(&mut self, key: Key) {
        let Overlay::Welcome { sel } = &mut self.overlay else {
            return;
        };
        if list_nav(key, sel, WAYS.len(), RING) {
            return;
        }
        if key == Key::Enter {
            let go = WAYS[(*sel).min(WAYS.len() - 1)].go;
            self.overlay = Overlay::None;
            go(self);
        }
    }
}

/// The rows each piece of the page lies on. What a small window has no room
/// for is left out, the least needed first.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    /// The picture: its first row and how many of its rows there are.
    picture: Option<(u16, u16)>,
    /// The name in large, or in one line.
    name: Option<(u16, bool)>,
    says: Option<u16>,
    /// The first way in, and whether a gap parts the two groups.
    ways: (u16, bool),
    /// What the picked one does: first row, and rows.
    about: Option<(u16, u16)>,
    promise: Option<u16>,
}

fn plan(room: u16, description_rows: u16) -> Plan {
    let ways = WAYS.len() as u16;
    let mut left = room.saturating_sub(ways);
    let mut full = false;
    let mut take = |n: u16| {
        full |= left < n;
        if !full {
            left -= n;
        }
        !full
    };
    // The most wanted first; where one has no room, the ones after it aren't
    // squeezed in either.
    let name = take(2);
    let about = take(1 + description_rows);
    let gap = take(1);
    let says = name && take(1);
    let picture = take(6);
    let promise = picture && take(2);
    let large = promise && says && take(6);
    let more_sky = if picture {
        let more = left.min(scene::H as u16 - 5);
        left -= more;
        more
    } else {
        0
    };
    // Under the ground a row of air, and another when there's plenty.
    let air = if picture && left >= 4 { 1 } else { 0 };
    left -= air;

    let mut y = left / 2;
    let mut plan = Plan::default();
    if picture {
        let rows = 5 + more_sky;
        plan.picture = Some((y, rows));
        y += rows + 1 + air;
    }
    if name {
        plan.name = Some((y, large));
        y += if large { 3 } else { 1 };
        if says {
            // The large name has a row of air on either side of the line
            // under it.
            y += u16::from(large);
            plan.says = Some(y);
            y += 1;
        }
        y += 1 + 2 * u16::from(large);
    }
    plan.ways = (y, gap);
    y += ways + u16::from(gap);
    if about {
        y += 1;
        plan.about = Some((y, description_rows));
        y += description_rows;
    }
    if promise {
        plan.promise = Some(y + 1);
    }
    plan
}

impl Plan {
    /// The same rows, on a page that starts at `top`.
    fn below(mut self, top: u16) -> Plan {
        self.ways.0 += top;
        for (y, _) in [&mut self.picture, &mut self.about].into_iter().flatten() {
            *y += top;
        }
        for y in [&mut self.says, &mut self.promise].into_iter().flatten() {
            *y += top;
        }
        if let Some((y, _)) = &mut self.name {
            *y += top;
        }
        self
    }
}

/// The page itself: the whole window, with nothing of the desk in view.
pub(super) fn draw_welcome(f: &mut Frame, app: &App, sel: usize, area: Rect, t: &Theme) {
    f.render_widget(Clear, area);
    if let Some(bg) = t.bg {
        f.buffer_mut().set_style(area, Style::default().bg(bg));
    }
    if area.width < 4 || area.height < 3 {
        return;
    }
    // The keys, along the bottom, where every box has them.
    let edge = 2.min(area.width / 4);
    let inner = Rect {
        x: area.x + edge,
        width: area.width - 2 * edge,
        ..area
    };
    let foot = hint::foot(
        "↑↓ choose   Enter go   Esc the menu",
        inner.width as usize,
        true,
    );
    let foot_h = (foot.len() as u16).min(area.height / 3);
    let body = Rect {
        height: area.height - foot_h - 1,
        ..area
    };
    for (i, row) in foot.iter().take(foot_h as usize).enumerate() {
        kit::foot_row(f, app, inner, body.bottom() + 1 + i as u16, row, t);
    }
    let line = "─".repeat(area.width as usize);
    f.render_widget(
        Span::styled(line, Style::default().fg(t.border)),
        Rect::new(area.x, body.bottom(), area.width, 1),
    );

    let column_width = COLUMN.min(body.width.saturating_sub(4).max(1));
    let about = wrapped(
        WAYS.get(sel).map_or("", |w| w.about),
        column_width.saturating_sub(2),
    );
    let plan = plan(body.height, about.len() as u16).below(body.y);
    if let Some((y, rows)) = plan.picture {
        draw_world(
            f,
            app,
            area.y,
            Rect {
                y,
                height: rows,
                ..body
            },
            t,
        );
    }
    let middle = |w: u16| Rect {
        x: body.x + (body.width.saturating_sub(w)) / 2,
        width: w.min(body.width),
        height: 1,
        ..body
    };
    if let Some((y, large)) = plan.name {
        let style = Style::default().fg(t.accent).add_modifier(Modifier::BOLD);
        if large && body.width > width(NAME[0]) as u16 {
            let at = middle(width(NAME[0]) as u16);
            for (i, row) in NAME.iter().enumerate() {
                let y = y + i as u16;
                f.render_widget(Span::styled(*row, style), Rect { y, ..at });
            }
        } else {
            let name = "W r O S";
            let y = y + u16::from(large);
            f.render_widget(
                Span::styled(name, style),
                Rect {
                    y,
                    ..middle(width(name) as u16)
                },
            );
        }
    }
    if let Some(y) = plan.says {
        f.render_widget(
            Span::styled(SAYS, Style::default().fg(t.text)),
            Rect {
                y,
                ..middle(width(SAYS) as u16)
            },
        );
    }

    // The ways in. In a window with fewer rows than that, the ones around
    // the picked one.
    let column = middle(column_width);
    let (top, gap) = plan.ways;
    let seen = (body.bottom().saturating_sub(top) as usize).min(WAYS.len());
    let first = kit::first_shown(sel, WAYS.len(), seen);
    for (i, way) in WAYS.iter().enumerate().skip(first).take(seen) {
        let y = top + (i - first) as u16 + u16::from(gap && i >= QUIETER);
        let at = Rect { y, ..column };
        let room = at.width as usize;
        f.render_widget(kit::row(i == sel, way.name, "", room, t), at);
        app.lands(at, Hit::Choose(i));
    }

    // What the picked one does.
    let Some((y, rows)) = plan.about else {
        return;
    };
    let under = Rect {
        x: column.x + 2.min(column.width),
        y,
        width: column.width.saturating_sub(2),
        height: rows,
    };
    f.render_widget(
        Paragraph::new(about).style(Style::default().fg(t.dim)),
        under,
    );
    if let Some(y) = plan.promise {
        f.render_widget(
            Span::styled(PROMISE, Style::default().fg(t.dim)),
            Rect {
                y,
                ..middle(width(PROMISE) as u16)
            },
        );
    }
}

fn wrapped(words: &str, room: u16) -> Vec<Line<'static>> {
    let sentence = kit::sentence(words);
    wrap_words(&sentence, room as usize)
        .into_iter()
        .map(Line::from)
        .collect()
}

/// The world of the theme, as wide as the window: in the middle as the
/// Pomodoro draws it, and to both sides the same country, going off into the
/// window's own colour. It grows while it's looked at, then stays.
fn draw_world(f: &mut Frame, app: &App, top: u16, at: Rect, t: &Theme) {
    let grown = (app.frame as f64 / GROWN).min(1.0);
    let place = Scenery::for_theme(t.world());
    let mut world = scene::render(place, Phase::Focus, grown, false, app.frame);
    // The Pomodoro marks on the ground how far along it is. Here the ground
    // is only ground, as it is when no timer runs.
    let still = scene::render(place, Phase::Idle, 0.0, false, app.frame);
    world[scene::H - 1].clone_from(&still[scene::H - 1]);
    let around = country(&world, place);
    let (w, h) = (scene::W as i32, scene::H as u16);
    let left = at.x as i32 + (at.width as i32 - w) / 2;
    // The sky goes up as far as there is window.
    let floor = at.bottom() - 1;
    let reach = (at.width as i32 / 2).clamp(1, 78) as f32;
    let buf = f.buffer_mut();
    for y in top..=floor {
        let up = floor - y;
        for x in at.x..at.right() {
            let dx = x as i32 - left;
            let here = (0..w).contains(&dx);
            let away = if here {
                0.0
            } else {
                let past = if dx < 0 { -dx } else { dx - w + 1 };
                (past as f32 / (reach - w as f32 / 2.0).max(1.0)).min(1.0)
            };
            let drawn = if here { &world } else { &around };
            let cell = (up < h && up < at.height)
                .then(|| drawn[(h - 1 - up) as usize][dx.rem_euclid(w) as usize])
                .filter(|(ch, _)| *ch != ' ');
            let (ch, colour) = match cell {
                Some((ch, ink)) => (ch, crate::ui::scene_colour(ink, t, false)),
                None if !here || up >= h => match star(x, y, app.frame) {
                    Some((ch, bright)) => (ch, blend(ground(t), t.dim, bright)),
                    None => continue,
                },
                None => continue,
            };
            let colour = if away > 0.0 {
                blend(colour, ground(t), 0.25 + 0.75 * away)
            } else {
                colour
            };
            if colour != Color::Reset
                && let Some(c) = buf.cell_mut((x, y))
            {
                c.set_char(ch).set_fg(colour);
            }
        }
    }
}

/// What the theme's page is drawn on. A dark theme leaves that to the
/// window, which is near enough to this.
fn ground(t: &Theme) -> Color {
    t.bg.unwrap_or(Color::Rgb(0x1a, 0x1b, 0x20))
}

/// The country on both sides of the world in the middle: the same hills and
/// trees, without what was built there, and the ground whole where it stood.
fn country(world: &[Vec<Cell>], place: Scenery) -> Vec<Vec<Cell>> {
    // A mountain is one of a range. A cabin is the only one for miles, and
    // so are a lone peak, a lighthouse and a boat.
    let stays = |(ch, ink): Cell| match (place, ink) {
        (Scenery::Peaks, Ink::Stone) => ch == '█',
        (Scenery::Peaks | Scenery::Lake, Ink::Trunk) => ch == '┃',
        (Scenery::Wave, Ink::Snow | Ink::Trunk) | (Scenery::Lighthouse, Ink::Snow) => false,
        (Scenery::Synthwave, Ink::Accent) => matches!(ch, '━' | '─'),
        // Of the farm, only the fence, and of the cats, only their table.
        (Scenery::Farm, _) => ch == '┼' || (ink, ch) == (Ink::Trunk, '─') || ink == Ink::Ground,
        (Scenery::Synthwave | Scenery::Cats, Ink::Flower) => false,
        (Scenery::Balloons, Ink::Flower | Ink::Trunk) => false,
        _ => stands_still(ink),
    };
    // What a hole is filled with, by what is on both sides of it.
    let calm = |ch| matches!(ch, '≈' | '~' | '◠');
    let between = |a: Cell, b: Cell| match (a.1, b.1) {
        _ if calm(a.0) && calm(b.0) => Some(('≈', Ink::Water)),
        (one, other) if one == other && place != Scenery::Cats => {
            let solid = |ch| matches!(ch, '▁'..='█' | '▌' | '▐' | '━' | '─');
            let fill = if a.0 == b.0 { a.0 } else { '█' };
            (solid(a.0) && solid(b.0)).then_some((fill, one))
        }
        _ => None,
    };
    let whole = |row: &Vec<Cell>| {
        let mut out: Vec<Cell> = row
            .iter()
            .map(|c| if stays(*c) { *c } else { (' ', Ink::Sky) })
            .collect();
        for a in 0..out.len() {
            let next = (a + 1..out.len()).find(|x| out[*x].0 != ' ');
            if let Some(b) = next.filter(|b| (2..=8).contains(&(b - a)))
                && let Some(cell) = between(out[a], out[b])
            {
                out[a..=b].fill(cell);
            }
        }
        out
    };
    world.iter().map(whole).collect()
}

/// What there can be more than one of: the country goes on to both sides,
/// and the sun, the moon and whoever lives there don't.
fn stands_still(ink: Ink) -> bool {
    matches!(
        ink,
        Ink::Tree
            | Ink::Trunk
            | Ink::Flower
            | Ink::Ground
            | Ink::Water
            | Ink::Foam
            | Ink::Snow
            | Ink::Sand
            | Ink::Glow(_)
    )
}

/// A star here, and how bright: few, far apart, each breathing in its own
/// time.
fn star(x: u16, y: u16, frame: u64) -> Option<(char, f32)> {
    let mut n = (u32::from(x) << 16 | u32::from(y)).wrapping_mul(0x9E37_79B1);
    n ^= n >> 15;
    n = n.wrapping_mul(0x85EB_CA77);
    n ^= n >> 13;
    if !n.is_multiple_of(61) {
        return None;
    }
    let slow = 60 + (n >> 8) % 70;
    let at = (frame as f32 + (n >> 4) as f32 % 997.0) / slow as f32;
    let bright = 0.35 + 0.35 * (at * std::f32::consts::TAU).sin().abs();
    Some((
        if (n >> 16).is_multiple_of(5) {
            '+'
        } else {
            '·'
        },
        bright,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a way does is said whole: two rows is all it has.
    #[test]
    fn what_a_way_does_fits_its_two_rows() {
        for way in &WAYS {
            let rows = wrapped(way.about, COLUMN - 2);
            assert!(rows.len() <= 2, "{}: {rows:?}", way.name);
        }
    }

    /// Every row a piece of the page takes, so none may be named twice.
    fn rows(p: &Plan) -> Vec<u16> {
        let mut out = Vec::new();
        if let Some((y, n)) = p.picture {
            out.extend(y..y + n);
        }
        if let Some((y, large)) = p.name {
            out.extend(y..y + if large { 3 } else { 1 });
        }
        out.extend(p.says);
        let (y, gap) = p.ways;
        for i in 0..WAYS.len() {
            out.push(y + i as u16 + u16::from(gap && i >= QUIETER));
        }
        if let Some((y, n)) = p.about {
            out.extend(y..y + n);
        }
        out.extend(p.promise);
        out
    }

    #[test]
    fn the_page_fits_any_window_and_nothing_lies_on_anything() {
        for room in WAYS.len() as u16..90 {
            let p = plan(room, 2);
            let mut all = rows(&p);
            let n = all.len();
            assert!(all.is_sorted(), "{room}: {p:?}");
            all.dedup();
            assert_eq!(all.len(), n, "two on one row at {room}: {p:?}");
            assert!(all.last() < Some(&room), "{room}: {p:?}");
        }
    }

    /// The tower, the castle and the cabin stand once, and there's no hole
    /// in the hills beside them where they'd have been.
    #[test]
    fn the_country_goes_on_without_what_was_built_there() {
        let around = |place| country(&scene::render(place, Phase::Focus, 1.0, false, 0), place);
        for place in [Scenery::Tower, Scenery::Castle, Scenery::Lighthouse] {
            for row in around(place) {
                let hills: String = row.iter().map(|c| c.0).collect();
                assert!(!hills.trim().contains(' '), "{place:?}: {hills}");
                let built = |c: &Cell| matches!(c.1, Ink::Stone | Ink::Snow | Ink::Warn);
                assert!(!row.iter().any(built), "{place:?}: {hills}");
            }
        }
        for alone in [Scenery::Cats, Scenery::Balloons, Scenery::Farm] {
            let left = around(alone).concat();
            let whose = |c: &Cell| c.1 == Ink::Flower || matches!(c.0, '▄' | '▟' | '▙' | '│');
            let kept = left.iter().filter(|c| whose(c) && c.1 != Ink::Tree);
            assert_eq!(kept.count(), 0, "{alone:?} has company: {left:?}");
        }
        let peaks: Vec<Cell> = around(Scenery::Peaks).concat();
        assert!(peaks.iter().any(|(_, ink)| *ink == Ink::Stone), "no range");
        assert!(!peaks.contains(&('▙', Ink::Trunk)), "a cabin on every hill");
    }

    #[test]
    fn more_room_never_takes_a_piece_away() {
        let pieces = |p: &Plan| {
            [
                p.name.is_some(),
                p.about.is_some(),
                p.says.is_some(),
                p.picture.is_some(),
                p.promise.is_some(),
                p.name.is_some_and(|(_, large)| large),
            ]
        };
        for room in WAYS.len() as u16..90 {
            let (less, more) = (pieces(&plan(room, 2)), pieces(&plan(room + 1, 2)));
            for (a, b) in less.iter().zip(more) {
                assert!(
                    !*a || b,
                    "{room}: {:?} then {:?}",
                    plan(room, 2),
                    plan(room + 1, 2)
                );
            }
        }
    }
}
