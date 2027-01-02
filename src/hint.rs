//! The keys at the foot of a box and along the status row: "Enter save  Esc
//! close". One way of writing them, and a click on one does what pressing it
//! would. How they look is in `ui.rs`.

use crate::text::width;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

/// The hints in a row, each with where it starts (a byte offset). Two or
/// more spaces, or " · ", stand between them.
pub(crate) fn split(text: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let gap = if rest.starts_with(" · ") {
            " · ".len()
        } else {
            rest.len() - rest.trim_start_matches(' ').len()
        };
        if gap > 0 {
            at += gap;
            continue;
        }
        let end = [rest.find("  "), rest.find(" · ")]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(rest.len());
        out.push((at, &rest[..end]));
        at += end;
    }
    out
}

/// The key a hint starts with: "Enter" of "Enter save". "type a name" is
/// about typing, and has none.
fn key_of(hint: &str) -> &str {
    if hint == "type" || hint.starts_with("type ") {
        return "";
    }
    ["any other key", "any key", "PgUp PgDn", "[ ]", "< >"]
        .into_iter()
        .find(|k| hint.starts_with(k))
        .unwrap_or_else(|| &hint[..hint.find(' ').unwrap_or(hint.len())])
}

/// What pressing a key, as it's written, comes to; and which of its columns
/// stand for it. "↑↓" is two keys side by side.
fn presses(key: &str) -> Vec<(std::ops::Range<usize>, KeyEvent)> {
    let plain = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let whole = |ev| vec![(0..width(key), ev)];
    if let Some(rest) = key
        .strip_prefix("Ctrl-")
        .or_else(|| key.strip_prefix('⌘'))
        .or_else(|| key.strip_prefix('^').filter(|s| !s.is_empty()))
    {
        return match one(rest) {
            Some(KeyCode::Char(c)) => whole(KeyEvent::new(
                KeyCode::Char(c.to_ascii_lowercase()),
                KeyModifiers::CONTROL,
            )),
            Some(code) => whole(KeyEvent::new(code, KeyModifiers::CONTROL)),
            None => Vec::new(),
        };
    }
    if let Some(rest) = key.strip_prefix("Alt-") {
        return presses(rest)
            .into_iter()
            .map(|(r, k)| {
                // The first of them takes the "Alt-" in front as well.
                let start = if r.start == 0 { 0 } else { r.start + 4 };
                (
                    start..r.end + 4,
                    KeyEvent::new(k.code, k.modifiers | KeyModifiers::ALT),
                )
            })
            .collect();
    }
    if key.starts_with("any ") {
        return whole(plain(KeyCode::Esc));
    }
    if let Some(code) = one(key) {
        return whole(plain(code));
    }
    // Several in one: "↑↓", "←→", "[ ]", "+/-", "PgUp/PgDn".
    let mut out = Vec::new();
    let mut at = 0;
    for part in key.split_inclusive([' ', '/']) {
        let name = part.trim_end_matches([' ', '/']);
        if let Some(code) = one(name) {
            out.push((at..at + width(name), plain(code)));
        } else {
            let mut x = at;
            for c in name.chars() {
                let w = width(c.encode_utf8(&mut [0; 4]));
                if let Some(code) = one(c.encode_utf8(&mut [0; 4])) {
                    out.push((x..x + w, plain(code)));
                }
                x += w;
            }
        }
        at += width(part);
    }
    out
}

/// One key by its name on the screen.
fn one(name: &str) -> Option<KeyCode> {
    Some(match name {
        "Esc" => KeyCode::Esc,
        "Enter" => KeyCode::Enter,
        "Tab" => KeyCode::Tab,
        "Shift-Tab" => KeyCode::BackTab,
        "Space" => KeyCode::Char(' '),
        "Backspace" => KeyCode::Backspace,
        "Delete" => KeyCode::Delete,
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PgUp" => KeyCode::PageUp,
        "PgDn" => KeyCode::PageDown,
        "↑" => KeyCode::Up,
        "↓" => KeyCode::Down,
        "←" => KeyCode::Left,
        "→" => KeyCode::Right,
        _ => {
            let mut cs = name.chars();
            match (cs.next()?, cs.as_str()) {
                (c, "") => KeyCode::Char(c),
                ('F', n) => KeyCode::F(n.parse().ok().filter(|n| (1..=12).contains(n))?),
                _ => return None,
            }
        }
    })
}

/// Where a click on this row of hints, drawn from (x, y), lands, and the
/// key it stands for. A hint with one key is one place, words and all; "↑↓
/// choose" is two small ones.
pub(crate) fn spots(text: &str, x: u16, y: u16, end: u16) -> Vec<(Rect, KeyEvent)> {
    let mut out = Vec::new();
    for (at, hint) in split(text) {
        let col = width(&text[..at]);
        let keys = presses(key_of(hint));
        let single = keys.len() == 1;
        for (r, k) in keys {
            let (from, to) = if single {
                (0, width(hint))
            } else {
                (r.start, r.end)
            };
            let from = x.saturating_add((col + from) as u16);
            let to = x.saturating_add((col + to) as u16).min(end);
            if to > from {
                out.push((Rect::new(from, y, to - from, 1), k));
            }
        }
    }
    out
}

/// The foot of a box, laid out over `room` columns: rows of (column, hint).
/// Esc, the way back, is always at the right end of the last row, and the
/// help beside it when there's room to spare.
pub(crate) fn foot(text: &str, room: usize, help: bool) -> Vec<Vec<(usize, String)>> {
    let mut hints: Vec<String> = split(text).into_iter().map(|(_, h)| h.into()).collect();
    let back = hints
        .iter()
        .rposition(|h| h.starts_with("Esc"))
        .map(|i| hints.remove(i));
    let long = |hs: &[String], gap: usize| {
        hs.iter().map(|h| width(h)).sum::<usize>() + gap * hs.len().saturating_sub(1)
    };
    let back_w = back.as_ref().map_or(0, |b| width(b));
    // One row, with air between; then tighter; then as many as it takes.
    let gap = if long(&hints, 3) + 3 + back_w <= room {
        3
    } else {
        2
    };
    let mut rows = Vec::new();
    let mut row: Vec<(usize, String)> = Vec::new();
    let mut x = 0;
    let n = hints.len();
    for (i, h) in hints.into_iter().enumerate() {
        let w = width(&h);
        // The last hint shares its row with the way back.
        let keep = if i + 1 == n && back_w > 0 {
            back_w + gap
        } else {
            0
        };
        if x > 0 && x + w + keep > room {
            rows.push(std::mem::take(&mut row));
            x = 0;
        }
        row.push((x, h));
        x += w + gap;
    }
    const HELP: &str = "F1 help";
    // Nowhere to go back to: the help has the corner to itself.
    if back.is_none() && help && x + width(HELP) <= room {
        row.push((room - width(HELP), HELP.into()));
    }
    if let Some(b) = back {
        if x > 0 && x + back_w > room {
            rows.push(std::mem::take(&mut row));
            x = 0;
        }
        let at = room.saturating_sub(back_w);
        if help && x + width(HELP) + 3 <= at {
            row.push((at - 3 - width(HELP), HELP.into()));
        }
        row.push((at, b));
    }
    rows.push(row);
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<String> {
        split(text)
            .into_iter()
            .map(|(_, h)| key_of(h).to_string())
            .collect()
    }

    #[test]
    fn each_hint_starts_with_its_key() {
        assert_eq!(keys(" Enter save   Esc close"), ["Enter", "Esc"]);
        assert_eq!(keys("type a name  Enter start it"), ["", "Enter"]);
        assert_eq!(
            keys("PgUp PgDn scroll · any key closes"),
            ["PgUp PgDn", "any key"]
        );
        assert_eq!(keys("[ ] track  < > move it"), ["[ ]", "< >"]);
    }

    #[test]
    fn a_written_key_is_the_key_it_names() {
        let at = |key: &str| -> Vec<(std::ops::Range<usize>, KeyCode, KeyModifiers)> {
            presses(key)
                .into_iter()
                .map(|(r, k)| (r, k.code, k.modifiers))
                .collect()
        };
        const NONE: KeyModifiers = KeyModifiers::NONE;
        assert_eq!(at("Esc"), [(0..3, KeyCode::Esc, NONE)]);
        assert_eq!(
            at("Ctrl-K"),
            [(0..6, KeyCode::Char('k'), KeyModifiers::CONTROL)]
        );
        assert_eq!(at("⌘K")[0].1, KeyCode::Char('k'));
        assert_eq!(at("F10"), [(0..3, KeyCode::F(10), NONE)]);
        assert_eq!(at("Shift-Tab")[0].1, KeyCode::BackTab);
        assert_eq!(
            at("↑↓"),
            [(0..1, KeyCode::Up, NONE), (1..2, KeyCode::Down, NONE)]
        );
        assert_eq!(
            at("Alt-↑↓"),
            [
                (0..5, KeyCode::Up, KeyModifiers::ALT),
                (5..6, KeyCode::Down, KeyModifiers::ALT)
            ]
        );
        assert_eq!(
            at("[ ]"),
            [
                (0..1, KeyCode::Char('['), NONE),
                (2..3, KeyCode::Char(']'), NONE)
            ]
        );
        assert_eq!(
            at("+/-"),
            [
                (0..1, KeyCode::Char('+'), NONE),
                (2..3, KeyCode::Char('-'), NONE)
            ]
        );
        assert_eq!(
            at("PgUp/PgDn"),
            [
                (0..4, KeyCode::PageUp, NONE),
                (5..9, KeyCode::PageDown, NONE)
            ]
        );
        assert_eq!(at("any other key")[0].1, KeyCode::Esc);
    }

    #[test]
    fn r14_source_shortcuts_include_their_descriptions() {
        let hits = spots("^Z undo  ^S save", 0, 1, 40);
        assert_eq!(hits.len(), 2);
        for ((area, key), (x, c)) in hits.into_iter().zip([(0, 'z'), (9, 's')]) {
            assert_eq!(area, Rect::new(x, 1, 7, 1));
            assert_eq!(key, KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
        }
    }

    #[test]
    fn a_click_lands_on_the_hint_under_it() {
        let s = spots(" Enter save   ↑↓ choose", 10, 5, 60);
        assert_eq!(
            s[0].0,
            Rect::new(11, 5, 10, 1),
            "key and words are one place"
        );
        assert_eq!(s[1].0, Rect::new(24, 5, 1, 1));
        assert_eq!(s[2].0, Rect::new(25, 5, 1, 1));
        assert_eq!(s.len(), 3);
        // What the edge cuts off can't be clicked beyond it.
        assert_eq!(spots("Esc close", 0, 0, 5)[0].0.width, 5);
        assert!(spots("  Esc close", 0, 0, 2).is_empty());
    }

    #[test]
    fn the_way_back_is_at_the_right_end_of_the_foot() {
        let one = foot("Enter save  Tab next  Esc close", 50, true);
        assert_eq!(
            one,
            [vec![
                (0, "Enter save".to_string()),
                (13, "Tab next".to_string()),
                (31, "F1 help".to_string()),
                (41, "Esc close".to_string())
            ]]
        );
        // No room for the help: it goes, never a row of its own.
        let tight = foot("Enter save  Tab next  Esc close", 34, true);
        assert_eq!(tight.len(), 1);
        assert_eq!(tight[0].last().unwrap().0, 25);
        assert!(!tight[0].iter().any(|(_, h)| h == "F1 help"));
        // Too long for a row: nothing is cut, and Esc is still last.
        for room in 12..60 {
            let rows = foot("Enter save  Tab next  ↑↓ choose  Esc close", room, true);
            for row in &rows {
                let mut end = 0;
                for (i, (x, h)) in row.iter().enumerate() {
                    assert!(i == 0 || *x >= end + 2, "{room}: {row:?}");
                    end = x + width(h);
                    assert!(end <= room, "{room}: {row:?}");
                }
            }
            assert_eq!(rows.last().unwrap().last().unwrap().1, "Esc close");
            assert_eq!(
                rows.iter()
                    .flatten()
                    .filter(|(_, h)| h != "F1 help")
                    .count(),
                4
            );
        }
    }
}
