//! What a click does on a box. Whatever can be clicked says so as it's drawn
//! (`App::lands`), so a click always means what's on the screen, and nearly
//! always means a key: the mouse can do what the keyboard can, in the same
//! words. The panes, the bars and the menus keep their own clicks.

use super::*;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// What a place on a box does when it's clicked.
#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    /// The same as pressing this key.
    Key(KeyEvent),
    /// A row of a list: a click picks it, and a click on the picked one is
    /// Enter.
    Row(usize),
    /// A row that's only picked: what Enter does is too much for a click.
    Go(usize),
    /// A row that acts at once.
    Choose(usize),
    /// Pick a row of a form, then press a key there so many times: how a
    /// click changes what the row holds.
    On(usize, KeyCode, usize),
}

impl App {
    /// Remember that a click in `r` does this. What's drawn later lies on
    /// top of what was drawn before.
    pub(crate) fn lands(&self, r: Rect, hit: Hit) {
        if r.width > 0 && r.height > 0 {
            self.box_hits.borrow_mut().push((r, hit));
        }
    }

    /// Move to a row of the box that's up as the arrow keys would, one step
    /// before it and then onto it, so whatever a box does on the way happens
    /// once and for that row.
    fn go_to_row(&mut self, i: usize) {
        let (on, back) = match self.overlay {
            Overlay::Cork { .. } => (Key::Right, Key::Left),
            _ => (Key::Down, Key::Up),
        };
        let Some(at) = self.overlay.row_mut().filter(|at| **at != i) else {
            return;
        };
        let key = if i > 0 {
            *at = i - 1;
            on
        } else {
            *at = 1;
            back
        };
        self.on_overlay_key(key);
    }

    /// A click on the box that's up. True when something there took it. A
    /// key it stands for waits in `clicked`, to go the way a pressed key does.
    pub(super) fn box_click(&mut self, x: u16, y: u16) -> bool {
        let under = self
            .box_hits
            .borrow()
            .iter()
            .rev()
            .find(|(r, _)| hit(*r, x, y))
            .map(|(_, h)| h.clone());
        let Some(what) = under else { return false };
        let press = |code| Some(KeyEvent::new(code, KeyModifiers::NONE));
        self.clicked = match what {
            Hit::Key(key) => Some(key),
            Hit::Row(i) if self.overlay.row_mut().is_some_and(|at| *at == i) => {
                press(KeyCode::Enter)
            }
            Hit::Row(i) | Hit::Go(i) => {
                self.go_to_row(i);
                None
            }
            Hit::Choose(i) => {
                self.go_to_row(i);
                press(KeyCode::Enter)
            }
            Hit::On(i, key, times) => {
                self.go_to_row(i);
                for _ in 1..times {
                    self.on_overlay_key(crate::plain_key(key));
                }
                press(key).filter(|_| times > 0)
            }
        };
        true
    }
}
