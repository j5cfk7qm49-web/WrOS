//! One desk over more than one screen.
//!
//! `Layout::root` is always the tree of the screen with the keyboard, so every
//! change to an arrangement works on that screen. The other screens' trees wait
//! beside it by the name sway has for the screen.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{DeskView, Layout, MAX_LEAVES, Node, Orientation, State};

/// Nothing in it when all views are on one screen, wherever sway put them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screens {
    /// The screen that `root` is on.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    here: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    away: BTreeMap<String, Node>,
}

impl Screens {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `seen` has the views of `root`, and gets the others. A name goes into sway's
    /// commands, so only what a connector can be called is let through.
    pub(super) fn valid(&self, seen: &mut Vec<DeskView>) -> bool {
        let plain = |name: &String| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
        };
        self.is_empty()
            || plain(&self.here)
                && !self.away.contains_key(&self.here)
                && self.away.keys().all(plain)
                && self
                    .away
                    .values()
                    .all(|tree| tree.valid_depth(0, false, seen))
    }
}

/// The screens that a setup key names, in its order.
fn names(setup: &str) -> Vec<String> {
    let name = |part: &str| part.rsplit_once(':').map(|(name, _)| name.to_owned());
    setup.split('+').filter_map(name).collect()
}

impl Layout {
    /// The tree of every screen, in an order that the keyboard doesn't change.
    pub fn trees(&self) -> Vec<(&str, &Node)> {
        let mut trees = vec![(self.screens.here.as_str(), &self.root)];
        trees.extend(self.screens.away.iter().map(|(name, tree)| (&**name, tree)));
        trees.sort_by_key(|(name, _)| *name);
        trees
    }

    /// Is it on more than one screen?
    pub fn on_two_screens(&self) -> bool {
        !self.screens.away.is_empty()
    }

    /// The screen a view is on, if that was chosen.
    pub fn screen_of(&self, view: DeskView) -> Option<&str> {
        let trees = self.trees().into_iter();
        let mut there = trees.filter(|(_, tree)| tree.all_views().contains(&view));
        there
            .next()
            .map(|(name, _)| name)
            .filter(|name| !name.is_empty())
    }

    /// Make the screen that has `view` the one with the keyboard.
    pub(super) fn turn_to(&mut self, view: DeskView) {
        if self.root.all_views().contains(&view) {
            return;
        }
        let away = &mut self.screens.away;
        let there = away
            .iter()
            .find(|(_, tree)| tree.all_views().contains(&view));
        let Some(name) = there.map(|(name, _)| name.clone()) else {
            return;
        };
        if let Some(tree) = away.remove(&name) {
            let here = std::mem::replace(&mut self.screens.here, name);
            away.insert(here, std::mem::replace(&mut self.root, tree));
        }
    }

    /// Close a view, and give the one that gets the keyboard. The last view of a screen
    /// leaves the screen empty.
    pub(super) fn remove(&mut self, view: DeskView) -> Option<DeskView> {
        self.turn_to(view);
        if let Some(next) = self.root.remove_view(view) {
            self.focus = next;
            return Some(next);
        }
        let (name, tree) = self.screens.away.pop_first()?;
        self.focus = tree.views()[0];
        self.root = tree;
        self.screens.here = name;
        Some(self.focus)
    }

    pub(super) fn swap(&mut self, a: DeskView, b: DeskView) {
        if self.root.contains(a) && self.root.contains(b) {
            self.root.swap_views(a, b);
            return;
        }
        self.turn_to(a);
        for tree in self.screens.away.values_mut() {
            if let (Some(first), Some(second)) = (self.root.tile_mut(a), tree.tile_mut(b)) {
                std::mem::swap(first, second);
                break;
            }
        }
        self.turn_to(self.focus);
    }

    /// Take the view with the keyboard to the next of these screens. `on` is where the
    /// views are when the arrangement doesn't say.
    pub(super) fn take_to_next_screen(
        &mut self,
        screens: &[String],
        on: &str,
    ) -> Result<bool, &'static str> {
        let here = if self.screens.here.is_empty() {
            on.to_owned()
        } else {
            self.screens.here.clone()
        };
        let Some(at) = screens.iter().position(|name| *name == here) else {
            return Ok(false);
        };
        let next = screens[(at + 1) % screens.len()].clone();
        if next == here {
            return Ok(false);
        }
        let view = self.focus;
        let mut tried = self.clone();
        let there = tried.screens.away.remove(&next);
        if tried.root.remove_view(view).is_some() {
            tried.screens.away.insert(here, tried.root);
        }
        tried.root = match there {
            None => Node::leaf(view),
            Some(mut tree) => {
                let beside = tree.views()[0];
                tree.open_relative(beside, view, Orientation::Horizontal, 0)?;
                tree
            }
        };
        tried.screens.here = next;
        if tried.leaf_count() > MAX_LEAVES {
            return Err(super::LIMIT_VIEWS);
        }
        if !tried.valid() {
            return Err(super::LIMIT_NESTING);
        }
        *self = tried;
        Ok(true)
    }

    /// Leave out what was on screens that aren't connected.
    pub(super) fn fit(&mut self, setup: &str) {
        if self.screens.is_empty() {
            return;
        }
        let connected = names(setup);
        self.screens.away.retain(|name, _| connected.contains(name));
        if !connected.contains(&self.screens.here) {
            let mut free = connected.into_iter();
            if let Some(name) = free.find(|name| !self.screens.away.contains_key(name)) {
                self.screens.here = name;
            } else if let Some((name, tree)) = self.screens.away.pop_first() {
                // Every screen that's left has views of its own, and keeps them.
                self.focus = tree.views()[0];
                self.root = tree;
                self.screens.here = name;
            } else {
                self.screens = Screens::default();
            }
        }
    }
}

impl State {
    /// Is there another screen to take a view to?
    pub(super) fn has_screens(&self) -> bool {
        names(self.active_setup()).len() > 1
    }

    /// Sway was asked which screens there are, and which one the views are on. The answer
    /// can be older than the last arrangement, which knows better while its screen is there.
    #[cfg(target_os = "linux")]
    pub(crate) fn found_on(&mut self, on: &str, setup: &str) {
        if !names(setup).contains(&self.on) {
            on.clone_into(&mut self.on);
        }
    }

    pub(super) fn take_to_next_screen(&mut self, current: DeskView) -> Option<&'static str> {
        let mut layout = match &self.saved {
            Some(layout) if layout.holds(current) => layout.clone(),
            _ => Layout::one(current),
        };
        layout.go_to(current);
        debug_assert!(layout.leaf_count() <= MAX_LEAVES);
        match layout.take_to_next_screen(&names(self.active_setup()), &self.on) {
            Ok(true) => {
                self.mode = if layout.is_multi() {
                    super::Mode::Pair
                } else {
                    super::Mode::Solo
                };
                self.saved = Some(layout);
                self.clear_confirmed_rects();
                self.pending = true;
                None
            }
            Ok(false) => Some("There is one screen. Connect another to take a view there."),
            Err(why) => Some(why),
        }
    }
}

#[cfg(test)]
#[path = "screens_tests.rs"]
mod tests;
