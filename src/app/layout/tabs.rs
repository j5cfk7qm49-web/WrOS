//! Views that share one tile and show one at a time, as tabs or as a stack.
//!
//! Sway knows nothing of them: it's given tiles. A tile remembers how its views
//! were split before, so going back to a split puts them where they were.

use serde::{Deserialize, Serialize};

use super::{
    Command, DeskView, LIMIT_NESTING, LIMIT_VIEWS, Layout, MAX_LEAVES, Mode, Node, Orientation,
    State,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tabs {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stacked: bool,
    split: Node,
}

/// How the views of a split are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Split,
    Tabs,
    Stack,
}

impl Show {
    pub fn next(self) -> Self {
        match self {
            Self::Split => Self::Tabs,
            Self::Tabs => Self::Stack,
            Self::Stack => Self::Split,
        }
    }
}

impl Tabs {
    pub fn views(&self) -> Vec<DeskView> {
        self.split.views()
    }

    /// Rows its names take at the top of the tile.
    pub fn rows(&self) -> u16 {
        if self.stacked {
            u16::try_from(self.split.leaf_count()).unwrap_or(u16::MAX)
        } else {
            1
        }
    }

    /// `seen` gets its views.
    pub(super) fn valid(&self, front: DeskView, seen: &mut Vec<DeskView>) -> bool {
        self.split.leaf_count() > 1
            && self.split.contains(front)
            && !self.split.has_tabs()
            && self.split.valid_depth(0, true, seen)
    }

    pub(super) fn replace(&mut self, target: DeskView, replacement: DeskView) {
        self.split.replace_view(target, replacement);
    }
}

impl Node {
    fn has_tabs(&self) -> bool {
        match self {
            Self::Leaf { tabs, .. } => tabs.is_some(),
            Self::Container { children, .. } => children.iter().any(Self::has_tabs),
        }
    }

    /// Every view, the ones behind others too.
    pub(super) fn all_views(&self) -> Vec<DeskView> {
        match self {
            Self::Leaf { view, tabs } => tabs.as_ref().map_or(vec![*view], |tabs| tabs.views()),
            Self::Container { children, .. } => children.iter().flat_map(Self::all_views).collect(),
        }
    }

    fn tile(&self, view: DeskView) -> Option<&Self> {
        match self {
            Self::Leaf { .. } => self.all_views().contains(&view).then_some(self),
            Self::Container { children, .. } => children.iter().find_map(|c| c.tile(view)),
        }
    }

    fn tile_mut(&mut self, view: DeskView) -> Option<&mut Self> {
        match self {
            Self::Leaf { .. } => self.all_views().contains(&view).then_some(self),
            Self::Container { children, .. } => children.iter_mut().find_map(|c| c.tile_mut(view)),
        }
    }

    /// The same views with every tile back to its split.
    fn unfolded(&self) -> Self {
        match self {
            Self::Leaf { view, tabs } => tabs
                .as_ref()
                .map_or(Self::leaf(*view), |tabs| tabs.split.clone()),
            Self::Container {
                orientation,
                display,
                shares,
                children,
            } => Self::Container {
                orientation: *orientation,
                display: *display,
                shares: shares.clone(),
                children: children.iter().map(Self::unfolded).collect(),
            },
        }
    }

    /// Make one tile of the split that `target` is in.
    fn fold(&mut self, target: DeskView, stacked: bool) -> bool {
        let Self::Container { children, .. } = self else {
            return false;
        };
        if children.iter_mut().any(|child| child.fold(target, stacked)) {
            return true;
        }
        let here = children
            .iter()
            .any(|child| matches!(child, Self::Leaf { view, .. } if *view == target));
        if here {
            let split = self.unfolded();
            *self = Self::Leaf {
                view: target,
                tabs: Some(Box::new(Tabs { stacked, split })),
            };
        }
        here
    }

    /// Take `target` out of a tile with others, and give the view that shows now.
    pub(super) fn close_tab(&mut self, target: DeskView) -> Option<DeskView> {
        let Self::Leaf { view, tabs } = self.tile_mut(target)? else {
            return None;
        };
        let folded = tabs.as_mut()?;
        let next = folded.split.remove_view(target)?;
        if *view == target {
            *view = next;
        }
        if folded.split.leaf_count() == 1 {
            *tabs = None;
        }
        Some(*view)
    }
}

impl Layout {
    /// Is there anything to arrange: two tiles, or one with several views?
    pub fn arranged(&self) -> bool {
        self.is_multi() || self.root.has_tabs()
    }

    pub fn all_views(&self) -> Vec<DeskView> {
        let trees = self.trees().into_iter();
        trees.flat_map(|(_, tree)| tree.all_views()).collect()
    }

    /// Is it in the layout, in front or behind another?
    pub fn holds(&self, view: DeskView) -> bool {
        self.trees()
            .iter()
            .any(|(_, tree)| tree.tile(view).is_some())
    }

    /// The views that share this one's tile.
    pub fn tabs(&self, view: DeskView) -> Option<&Tabs> {
        let tile = self.trees().into_iter().find_map(|(_, t)| t.tile(view));
        match tile? {
            Node::Leaf { tabs, .. } => tabs.as_deref(),
            Node::Container { .. } => None,
        }
    }

    /// Give the keyboard to a view, and show it if it's behind another.
    pub fn go_to(&mut self, target: DeskView) -> bool {
        self.turn_to(target);
        let Some(Node::Leaf { view, .. }) = self.root.tile_mut(target) else {
            return false;
        };
        *view = target;
        self.focus = target;
        true
    }

    pub fn showing(&self) -> Show {
        match self.tabs(self.focus) {
            None => Show::Split,
            Some(tabs) if tabs.stacked => Show::Stack,
            Some(_) => Show::Tabs,
        }
    }

    /// Give back whether anything changed.
    pub(super) fn show(&mut self, show: Show) -> Result<bool, &'static str> {
        if show == self.showing() {
            return Ok(false);
        }
        let stacked = show == Show::Stack;
        let focus = self.focus;
        if show != Show::Split {
            if let Some(Node::Leaf {
                tabs: Some(tabs), ..
            }) = self.root.tile_mut(focus)
            {
                tabs.stacked = stacked;
                return Ok(true);
            }
            return Ok(self.root.fold(focus, stacked));
        }
        let Some(split) = self.tabs(focus).map(|tabs| tabs.split.clone()) else {
            return Ok(false);
        };
        let axis = match &split {
            Node::Container { orientation, .. } => *orientation,
            Node::Leaf { .. } => Orientation::Horizontal,
        };
        let views = split.views();
        let room = self.leaf_count() - 1 + views.len();
        // Where the old split no longer fits, its views go in one row.
        let row = Node::container(axis, views.into_iter().map(Node::leaf).collect());
        for tree in [split, row] {
            let mut tried = self.clone();
            if let Some(tile) = tried.root.tile_mut(focus) {
                *tile = tree;
            }
            if tried.valid() {
                *self = tried;
                return Ok(true);
            }
        }
        Err(if room > MAX_LEAVES {
            LIMIT_VIEWS
        } else {
            LIMIT_NESTING
        })
    }
}

impl State {
    /// Is there one tile on the screen, with other views behind the one that shows?
    pub(crate) fn alone_with_tabs(&self, current: DeskView) -> bool {
        self.mode == Mode::Solo
            && self.saved.as_ref().is_some_and(|layout| {
                !layout.is_multi() && layout.contains(current) && layout.root.has_tabs()
            })
    }

    /// The names at the top of the tile that shows `view`.
    pub(crate) fn strip(&self, view: DeskView) -> Option<&Tabs> {
        let layout = self.saved.as_ref()?;
        let there = self.mode != Mode::Solo || self.alone_with_tabs(view);
        layout.tabs(view).filter(|_| there && layout.contains(view))
    }

    /// Is it open, but behind another tab?
    #[cfg(target_os = "linux")]
    pub(crate) fn behind(&self, view: DeskView) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|layout| layout.holds(view) && !layout.contains(view))
    }

    /// The one row that changes how the split with the keyboard is shown.
    pub(super) fn show_choice(&self) -> Option<Command> {
        let layout = self.saved.as_ref()?;
        let next = layout.showing().next();
        let changes = layout.clone().show(next);
        matches!(changes, Ok(true)).then_some(Command::Show(next))
    }
}

#[cfg(test)]
#[path = "tabs_tests.rs"]
mod tests;
