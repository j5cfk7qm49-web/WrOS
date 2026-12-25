//! Writing with the outline beside the page, or with the chapter alone on the
//! screen and a line above it that says where you are.

use super::*;
use crate::text::{thousands, truncate, width};
use crate::theme::Theme;
use ratatui::Frame;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

impl App {
    /// *Settings › Writing › Editor › Outline while writing*.
    pub(crate) fn toggle_outline_beside(&mut self) {
        self.outline_beside = !self.outline_beside;
        let on = self.outline_beside;
        Self::save_setting(|s| s.outline_beside = on);
        self.msg = if on {
            "the outline stays beside the page".into()
        } else {
            "the chapter has the screen · Tab brings the outline".into()
        };
    }

    /// Is the outline there while it isn't what the keys are for?
    pub(crate) fn chapter_alone(&self) -> bool {
        !self.outline_beside
            && !self.focus_mode
            && self.focus != Focus::Tree
            && self.view_open(Pane::Primary).is_some()
    }

    /// The names above a scene, from its part down.
    fn path_to(&self, scene: usize) -> Vec<&str> {
        let mut names = Vec::new();
        let mut at = Some(scene);
        while let Some(i) = at {
            names.push(self.project.nodes[i].title.as_str());
            at = self.parents[i];
        }
        names.reverse();
        names
    }

    /// The first scene of the chapter after this one.
    fn next_chapter(&self, scene: usize) -> Option<usize> {
        let here = self.parents[scene]?;
        if !self.project.nodes[scene].in_manuscript {
            return None;
        }
        (scene + 1..self.project.nodes.len()).find(|&i| {
            let node = &self.project.nodes[i];
            node.in_manuscript && node.kind == Kind::Scene && self.parents[i] != Some(here)
        })
    }

    /// The line above the chapter.
    pub(crate) fn draw_path(&mut self, f: &mut Frame, area: Rect, t: &Theme) {
        self.path_hits = Default::default();
        let Some(scene) = self.open else {
            return;
        };
        let room = usize::from(area.width);
        let next = self.next_chapter(scene).and_then(|i| self.parents[i]);
        let next = next.map_or(String::new(), |p| {
            format!("{} ›", self.project.nodes[p].title)
        });
        let next = if width(&next) * 3 > room {
            String::new()
        } else {
            next
        };
        let title = self.project.meta.title.trim();
        let title = if title.is_empty() { "Untitled" } else { title };
        let mut names = vec![title];
        names.extend(self.path_to(scene));
        let mut path = names.join(" › ");
        if let Some((words, target)) = self.scene_target() {
            path = format!("{path} · {} / {}", thousands(words), thousands(target));
        }
        let path = truncate(&path, room.saturating_sub(width(&next) + 2));
        let (wide, after) = (width(&path) as u16, width(&next) as u16);
        let dim = Style::default().fg(t.dim);
        let line = |s: String| Paragraph::new(Line::from(Span::styled(s, dim)));
        let here = Rect {
            width: wide.min(area.width),
            height: 1.min(area.height),
            ..area
        };
        f.render_widget(line(path), here);
        let there = Rect {
            x: area.right().saturating_sub(after),
            width: after,
            height: 1.min(area.height),
            ..area
        };
        f.render_widget(line(next), there);
        self.path_hits = [here, there];
    }

    /// A click on that line: the outline, or the next chapter.
    pub(crate) fn path_click(&mut self, x: u16, y: u16) -> bool {
        if !self.chapter_alone() {
            return false;
        }
        let [here, there] = self.path_hits;
        if hit(here, x, y) {
            self.flush();
            self.focus = Focus::Tree;
        } else if hit(there, x, y) {
            if let Some(next) = self.open.and_then(|i| self.next_chapter(i)) {
                self.open_scene(next);
            }
        } else {
            return false;
        }
        true
    }
}
