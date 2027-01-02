//! Four desks, each with its own arrangement of views.
//!
//! One is in front, and it's the only one with windows. The others are saved
//! trees. A view is open on one desk at a time, because the app has one place in
//! a book and one cursor in a scene.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Command, DeskView, LIMIT_VIEWS, Layout, Mode, Node, Orientation, State, UNAVAILABLE};

pub const DESKS: usize = 4;

/// Desks count from 0 here and from 1 for the writer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Desks {
    front: usize,
    /// Every desk with something on it, but the one in front.
    #[serde(default)]
    others: BTreeMap<usize, Layout>,
}

impl Desks {
    /// Is there only the first desk? Then a record says nothing about desks.
    pub(super) fn only_one(&self) -> bool {
        self.front == 0 && self.others.is_empty()
    }

    /// Leave out what was on screens that aren't connected.
    pub(super) fn fit(&mut self, setup: &str) {
        for layout in self.others.values_mut() {
            layout.fit(setup);
        }
    }

    /// Can `front` stand with them: no view twice, and no desk past the last?
    pub(super) fn valid(&self, front: &Layout) -> bool {
        let mut views = front.all_views();
        for (&n, layout) in &self.others {
            if n >= DESKS || n == self.front || !layout.valid() {
                return false;
            }
            views.extend(layout.all_views());
        }
        let count = views.len();
        views.sort_by_key(|view| *view as u8);
        views.dedup();
        self.front < DESKS && views.len() == count
    }
}

impl Layout {
    pub(super) fn one(view: DeskView) -> Self {
        Self {
            root: Node::leaf(view),
            focus: view,
            book: None,
            screens: Default::default(),
        }
    }
}

impl State {
    /// The desk in front.
    pub(crate) fn desk(&self) -> usize {
        self.desks.front
    }

    /// The desks with something on them.
    pub(crate) fn desks_in_use(&self) -> Vec<usize> {
        let used = |n: &usize| *n == self.desks.front || self.desks.others.contains_key(n);
        (0..DESKS).filter(used).collect()
    }

    /// The desk behind the one in front that has this view.
    pub(crate) fn desk_with(&self, view: DeskView) -> Option<usize> {
        let mut others = self.desks.others.iter();
        others.find_map(|(&n, layout)| layout.holds(view).then_some(n))
    }

    /// Is it on any desk, in front or behind a tab?
    pub(crate) fn holds(&self, view: DeskView) -> bool {
        self.saved.as_ref().is_some_and(|l| l.holds(view)) || self.desk_with(view).is_some()
    }

    /// The views of a desk that isn't in front.
    pub(crate) fn views_on(&self, desk: usize) -> Vec<DeskView> {
        let layout = self.desks.others.get(&desk);
        layout.map(Layout::all_views).unwrap_or_default()
    }

    /// Rows for View › Desks: every other desk with something on it, and each one this view
    /// could go to.
    pub fn desk_choices(&self) -> Vec<Command> {
        if !self.available {
            return Vec::new();
        }
        let behind = |n: &usize| *n != self.desks.front;
        let used = self.desks_in_use().into_iter().filter(behind);
        let any = (0..DESKS).filter(behind);
        let mut rows: Vec<_> = used.map(Command::Desk).collect();
        rows.extend(any.map(Command::TakeToDesk));
        rows.extend(self.has_screens().then_some(Command::ToScreen));
        rows
    }

    /// The desk in front as it would be kept: its arrangement, or the one view.
    fn front_desk(&self, current: DeskView) -> Layout {
        match &self.saved {
            Some(layout) if layout.holds(current) => {
                let mut layout = layout.clone();
                layout.go_to(current);
                layout
            }
            // A view over the whole screen, and an arrangement behind it.
            Some(layout) if layout.arranged() => layout.clone(),
            _ => Layout::one(current),
        }
    }

    /// Bring another desk to the front, and give the view that has the keyboard there.
    pub(crate) fn go_to_desk(
        &mut self,
        desk: usize,
        current: DeskView,
    ) -> Result<Option<DeskView>, String> {
        if !self.available {
            return Err(UNAVAILABLE.into());
        }
        if desk == self.desks.front {
            return Ok(None);
        }
        let Some(layout) = self.desks.others.get(&desk).cloned() else {
            let n = desk + 1;
            return Err(format!(
                "Desk {n} is empty. Super+Ctrl+Shift+{n} takes this view there."
            ));
        };
        let left = self.front_desk(current);
        self.show_desk(desk, layout, Some(left));
        Ok(self.saved.as_ref().map(|layout| layout.focus))
    }

    /// Take the view with the keyboard to another desk, and go there with it.
    pub(crate) fn take_to_desk(
        &mut self,
        desk: usize,
        current: DeskView,
    ) -> Result<Option<DeskView>, String> {
        if !self.available {
            return Err(UNAVAILABLE.into());
        }
        if desk == self.desks.front {
            return Ok(None);
        }
        let mut left = Some(self.front_desk(current));
        let mut book = None;
        if let Some(layout) = left.as_mut().filter(|layout| layout.holds(current)) {
            if current == DeskView::Read {
                book = layout.book.take();
            }
            if layout.remove(current).is_none() {
                left = None;
            }
        }
        let mut there = match self.desks.others.get(&desk).cloned() {
            None => Layout::one(current),
            Some(mut layout) => {
                let beside = layout.focus;
                if layout.leaf_count() >= super::MAX_LEAVES {
                    return Err(LIMIT_VIEWS.into());
                }
                layout
                    .root
                    .open_relative(beside, current, Orientation::Horizontal, 0)?;
                layout.focus = current;
                layout
            }
        };
        if book.is_some() {
            there.book = book;
        }
        if !there.valid() {
            return Err(LIMIT_VIEWS.into());
        }
        self.show_desk(desk, there, left);
        Ok(Some(current))
    }

    fn show_desk(&mut self, desk: usize, there: Layout, left: Option<Layout>) {
        self.edits_waiting_for_screens.clear();
        self.desks_before
            .push((self.desks.clone(), self.saved.clone()));
        self.desks.others.remove(&desk);
        let from = std::mem::replace(&mut self.desks.front, desk);
        if let Some(left) = left {
            self.desks.others.insert(from, left);
        }
        self.mode = if there.is_multi() {
            Mode::Pair
        } else {
            Mode::Solo
        };
        self.saved = Some(there);
        self.clear_confirmed_rects();
        self.pending = true;
    }

    pub(crate) fn close_lone_second(&mut self) -> bool {
        if self.mode != Mode::Solo
            || !self
                .saved
                .as_ref()
                .is_some_and(|l| l.focus == DeskView::Second && l.all_views().len() == 1)
        {
            return false;
        }
        let desk = self.desk_with(DeskView::Write).unwrap_or(self.desks.front);
        let mut layout = self
            .desks
            .others
            .get(&desk)
            .cloned()
            .unwrap_or_else(|| Layout::one(DeskView::Write));
        layout.go_to(DeskView::Write);
        self.show_desk(desk, layout, None);
        true
    }
    /// Sway couldn't show the last change, and `layout` comes back. Go to the desk it's on.
    pub(crate) fn go_back_to(&mut self, layout: &Layout) {
        let there = |other: &Layout| other.trees() == layout.trees();
        if self.saved.as_ref().is_some_and(there) {
            return;
        }
        // Of several changes sway may have shown some. Otherwise it's the first.
        let before = std::mem::take(&mut self.desks_before);
        let at = before
            .iter()
            .rposition(|(_, was)| was.as_ref().is_some_and(there))
            .unwrap_or(0);
        let before = before.into_iter().nth(at).map(|(desks, _)| desks);
        let desk = self.desks.others.iter().find(|(_, other)| there(other));
        if let Some(desk) = desk.map(|(&n, _)| n) {
            self.desks.others.remove(&desk);
            let from = std::mem::replace(&mut self.desks.front, desk);
            if let Some(left) = self.saved.take() {
                self.desks.others.insert(from, left);
            }
        } else if let Some(before) = before.filter(|before| before.valid(layout)) {
            self.desks = before;
            return;
        }
        // No view is on two desks, whatever happened.
        let views = layout.all_views();
        let apart = |other: &Layout| !views.iter().any(|&view| other.holds(view));
        self.desks.others.retain(|_, other| apart(other));
    }

    /// The view to show alone after a failure, when `current` belongs to another desk.
    pub(crate) fn view_in_front(&self, current: DeskView) -> DeskView {
        match &self.saved {
            Some(layout) if self.desk_with(current).is_some() => layout.focus,
            _ => current,
        }
    }
}

#[cfg(test)]
#[path = "desks_tests.rs"]
mod tests;
