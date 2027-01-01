//! Platform-neutral desk layout tree, commands, and per-project persistence.
//!
//! Pure model with no Sway or Wayland dependencies so the future standalone
//! desktop application can reuse it directly.

use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::outline::DeskView;

mod desks;
mod screens;
mod tabs;
use desks::Desks;
pub use screens::Screens;
pub use tabs::{Show, Tabs};

/// Maximum leaves in a single desk layout.
pub const MAX_LEAVES: usize = 4;
/// Maximum container nesting depth (root container + at most one child container).
pub const MAX_CONTAINER_DEPTH: usize = 2;
/// Maximum size in bytes for a saved `desk-layouts/<key>.json` record (16 KiB).
pub const MAX_RECORD_BYTES: usize = 16 * 1024;
/// Minimum share in permille for a child inside a split container.
pub const MIN_SHARE: u16 = 100;
/// Minimum comfortable tile width in cells (34 cols = 272 px in 8x16 Unifont).
pub const MIN_VIEW_COLS: u16 = 34;
/// Minimum comfortable tile height in cells (10 rows = 160 px in 8x16 Unifont).
pub const MIN_VIEW_ROWS: u16 = 10;
/// Default screen setup key when a single unnamed output is active.
pub const DEFAULT_SETUP: &str = "default";

pub const UNAVAILABLE: &str = "Multi-view layout is unavailable. Switch views to keep working.";
pub const TOO_NARROW: &str = "Too narrow\nCtrl-D then F1 for help";
const LIMIT_VIEWS: &str = "At most four views can be open at once.";
const LIMIT_NESTING: &str = "Views can be nested at most one level deep.";
const CANNOT_CLOSE_LAST: &str = "Cannot close the last view.";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Orientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DisplayMode {
    #[default]
    Split,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Node {
    Leaf {
        view: DeskView,
        /// The views that share this tile, if there are others behind this one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tabs: Option<Box<Tabs>>,
    },
    Container {
        orientation: Orientation,
        #[serde(default)]
        display: DisplayMode,
        shares: Vec<u16>,
        children: Vec<Node>,
    },
}

/// A view's bounds in model units or in compositor coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ViewRect {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
}

impl Node {
    pub fn leaf(view: DeskView) -> Self {
        Self::Leaf { view, tabs: None }
    }

    pub fn container(orientation: Orientation, children: Vec<Node>) -> Self {
        let shares = equal_shares(children.len());
        Self::Container {
            orientation,
            display: DisplayMode::Split,
            shares,
            children,
        }
    }

    pub fn leaf_count(&self) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Container { children, .. } => children.iter().map(Self::leaf_count).sum(),
        }
    }

    pub fn views(&self) -> Vec<DeskView> {
        let mut out = Vec::with_capacity(MAX_LEAVES);
        self.collect_views(&mut out);
        out
    }

    #[cfg(target_os = "linux")]
    fn same_split_tree(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Container {
                    orientation,
                    children,
                    ..
                },
                Self::Container {
                    orientation: axis,
                    children: siblings,
                    ..
                },
            ) => {
                orientation == axis
                    && children.len() == siblings.len()
                    && children
                        .iter()
                        .zip(siblings)
                        .all(|(a, b)| a.same_split_tree(b))
            }
            _ => self == other,
        }
    }

    fn collect_views(&self, out: &mut Vec<DeskView>) {
        match self {
            Self::Leaf { view, .. } => out.push(*view),
            Self::Container { children, .. } => {
                for child in children {
                    child.collect_views(out);
                }
            }
        }
    }

    pub fn contains(&self, target: DeskView) -> bool {
        match self {
            Self::Leaf { view, .. } => *view == target,
            Self::Container { children, .. } => children.iter().any(|c| c.contains(target)),
        }
    }

    /// `folded` is the split a tile remembers. It isn't on the screen, so only the
    /// number of views there are limits it.
    fn valid_depth(&self, depth: usize, folded: bool, seen: &mut Vec<DeskView>) -> bool {
        let (most, deepest) = if folded {
            (DeskView::ALL.len(), DeskView::ALL.len())
        } else {
            (MAX_LEAVES, MAX_CONTAINER_DEPTH)
        };
        match self {
            Self::Leaf {
                view,
                tabs: Some(tabs),
            } => tabs.valid(*view, seen),
            Self::Leaf { view, .. } => {
                if seen.contains(view) {
                    return false;
                }
                seen.push(*view);
                true
            }
            Self::Container {
                shares, children, ..
            } => {
                if depth >= deepest {
                    return false;
                }
                if !(2..=most).contains(&children.len()) || shares.len() != children.len() {
                    return false;
                }
                if shares.iter().any(|&s| s == 0 || s >= 1000) {
                    return false;
                }
                let sum: u32 = shares.iter().map(|&s| u32::from(s)).sum();
                if sum != 1000 {
                    return false;
                }
                children
                    .iter()
                    .all(|child| child.valid_depth(depth + 1, folded, seen))
            }
        }
    }

    fn leaf_rects(&self, bounds: ViewRect) -> Vec<(DeskView, ViewRect)> {
        let mut out = Vec::with_capacity(MAX_LEAVES);
        self.collect_rects(bounds, &mut out);
        out
    }

    fn collect_rects(&self, bounds: ViewRect, out: &mut Vec<(DeskView, ViewRect)>) {
        match self {
            Self::Leaf { view, .. } => out.push((*view, bounds)),
            Self::Container {
                orientation,
                shares,
                children,
                ..
            } => {
                let total = match orientation {
                    Orientation::Horizontal => bounds.width,
                    Orientation::Vertical => bounds.height,
                };
                let mut offset = 0i64;
                let last = children.len().saturating_sub(1);
                for (i, (child, &share)) in children.iter().zip(shares).enumerate() {
                    let span = if i == last {
                        total.saturating_sub(offset)
                    } else {
                        (total * i64::from(share) + 500) / 1000
                    };
                    let rect = match orientation {
                        Orientation::Horizontal => ViewRect {
                            x: bounds.x + offset,
                            y: bounds.y,
                            width: span,
                            height: bounds.height,
                        },
                        Orientation::Vertical => ViewRect {
                            x: bounds.x,
                            y: bounds.y + offset,
                            width: bounds.width,
                            height: span,
                        },
                    };
                    child.collect_rects(rect, out);
                    offset = offset.saturating_add(span);
                }
            }
        }
    }

    fn equalise(&mut self) {
        if let Self::Container {
            shares, children, ..
        } = self
        {
            *shares = equal_shares(children.len());
            for child in children {
                child.equalise();
            }
        }
    }

    /// Whole tiles change places, with the views behind them.
    fn swap_views(&mut self, a: DeskView, b: DeskView) {
        let mut tiles = Vec::with_capacity(MAX_LEAVES);
        self.collect_tiles(&mut tiles);
        let showing = |view: DeskView| {
            let shows = |tile: &&Self| matches!(tile, Self::Leaf { view: v, .. } if *v == view);
            tiles.iter().find(shows).cloned()
        };
        if let (Some(at_a), Some(at_b)) = (showing(a), showing(b)) {
            self.put_tiles(a, &at_b, b, &at_a);
        }
    }

    fn collect_tiles(&self, out: &mut Vec<Self>) {
        match self {
            Self::Leaf { .. } => out.push(self.clone()),
            Self::Container { children, .. } => {
                for child in children {
                    child.collect_tiles(out);
                }
            }
        }
    }

    fn put_tiles(&mut self, a: DeskView, for_a: &Self, b: DeskView, for_b: &Self) {
        match self {
            Self::Leaf { view, .. } if *view == a => *self = for_a.clone(),
            Self::Leaf { view, .. } if *view == b => *self = for_b.clone(),
            Self::Leaf { .. } => {}
            Self::Container { children, .. } => {
                for child in children {
                    child.put_tiles(a, for_a, b, for_b);
                }
            }
        }
    }

    fn replace_view(&mut self, target: DeskView, replacement: DeskView) -> bool {
        match self {
            Self::Leaf { view, tabs } => {
                if *view == target {
                    *view = replacement;
                    if let Some(tabs) = tabs {
                        tabs.replace(target, replacement);
                    }
                    true
                } else {
                    false
                }
            }
            Self::Container { children, .. } => children
                .iter_mut()
                .any(|c| c.replace_view(target, replacement)),
        }
    }

    /// Find the innermost container containing `target` and set its orientation.
    fn set_focused_orientation(&mut self, target: DeskView, new_orientation: Orientation) -> bool {
        match self {
            Self::Leaf { .. } => false,
            Self::Container {
                orientation,
                children,
                ..
            } => {
                for child in children.iter_mut() {
                    if child.set_focused_orientation(target, new_orientation) {
                        return true;
                    }
                }
                if children
                    .iter()
                    .any(|c| matches!(c, Self::Leaf { view, .. } if *view == target))
                {
                    *orientation = new_orientation;
                    return true;
                }
                false
            }
        }
    }

    /// The deepest enclosing split that meets the command's requirements.
    fn focused_split_depth(
        &self,
        target: DeskView,
        eligible: impl Fn(Orientation, usize) -> bool + Copy,
    ) -> Option<usize> {
        let Self::Container {
            orientation,
            children,
            ..
        } = self
        else {
            return None;
        };
        let child = children.iter().find(|child| child.contains(target))?;
        child
            .focused_split_depth(target, eligible)
            .map(|depth| depth + 1)
            .or_else(|| eligible(*orientation, children.len()).then_some(0))
    }

    fn split_at_depth(&mut self, target: DeskView, depth: usize) -> Option<&mut Self> {
        if depth == 0 {
            return Some(self);
        }
        let Self::Container { children, .. } = self else {
            return None;
        };
        children
            .iter_mut()
            .find(|child| child.contains(target))?
            .split_at_depth(target, depth - 1)
    }

    fn preset_depth(&self, target: DeskView) -> Option<usize> {
        self.focused_split_depth(target, |_, count| count == 2)
    }

    /// Set a 2-child focused container's shares to `[ratio, 1000 - ratio]`.
    fn set_focused_preset(&mut self, target: DeskView, ratio: u16) -> bool {
        let Some(depth) = self.preset_depth(target) else {
            return false;
        };
        let Some(Self::Container { shares, .. }) = self.split_at_depth(target, depth) else {
            return false;
        };
        let ratio = ratio.clamp(MIN_SHARE, 1000 - MIN_SHARE);
        shares[0] = ratio;
        shares[1] = 1000 - ratio;
        true
    }

    fn divider_depth(&self, target: DeskView, direction: Direction) -> Option<usize> {
        self.focused_split_depth(target, |axis, _| axis == direction.orientation())
    }

    /// Adjust the innermost container enclosing `target` whose axis matches `direction`.
    fn move_divider(
        &mut self,
        target: DeskView,
        direction: Direction,
        step: u16,
        _geometry: Option<(&[(DeskView, ViewRect)], bool)>,
        _require_geometry: bool,
    ) -> bool {
        let Some(depth) = self.divider_depth(target, direction) else {
            return false;
        };
        let Some(Self::Container {
            orientation: _orientation,
            shares,
            children,
            ..
        }) = self.split_at_depth(target, depth)
        else {
            return false;
        };
        let Some(idx) = children.iter().position(|child| child.contains(target)) else {
            return false;
        };
        // Move the divider after the focused child, or before it at the end.
        let left_idx = idx.min(children.len().saturating_sub(2));
        let right_idx = left_idx + 1;
        if right_idx >= shares.len() {
            return false;
        }
        let shrink_left = matches!(direction, Direction::Left | Direction::Up);
        let pair_total = shares[left_idx].saturating_add(shares[right_idx]);
        let min_share = MIN_SHARE.min(pair_total / 2).max(1);
        let max_left = pair_total.saturating_sub(min_share);
        let left = shares[left_idx];
        let next_left = if shrink_left {
            left.saturating_sub(step).max(min_share).min(left)
        } else {
            left.saturating_add(step).min(max_left).max(left)
        };
        if next_left == left {
            return false;
        }
        #[cfg(target_os = "linux")]
        if shares.len() > 2 {
            if let Some((rects, applied)) = _geometry {
                return crate::display::move_divider_shares(
                    *_orientation,
                    children,
                    shares,
                    left_idx,
                    next_left,
                    rects,
                    applied,
                );
            }
            if _require_geometry {
                return false;
            }
        }
        shares[left_idx] = next_left;
        shares[right_idx] = pair_total - next_left;
        true
    }

    /// Open `new_view` adjacent to `target` along `axis`, respecting `MAX_LEAVES` and `MAX_CONTAINER_DEPTH`.
    fn open_relative(
        &mut self,
        target: DeskView,
        new_view: DeskView,
        axis: Orientation,
        depth: usize,
    ) -> Result<bool, &'static str> {
        match self {
            Self::Leaf { view, .. } => {
                if *view != target {
                    return Ok(false);
                }
                if depth >= MAX_CONTAINER_DEPTH {
                    return Err(LIMIT_NESTING);
                }
                let here = std::mem::replace(self, Self::leaf(new_view));
                *self = Self::container(axis, vec![here, Self::leaf(new_view)]);
                Ok(true)
            }
            Self::Container {
                orientation,
                shares,
                children,
                ..
            } => {
                // Direct leaf child match: if orientation matches, insert sibling in place.
                if *orientation == axis
                    && let Some(idx) = children
                        .iter()
                        .position(|c| matches!(c, Self::Leaf { view, .. } if *view == target))
                {
                    if children.len() >= MAX_LEAVES {
                        return Err(LIMIT_VIEWS);
                    }
                    children.insert(idx + 1, Self::leaf(new_view));
                    *shares = insert_share(shares, idx);
                    return Ok(true);
                }
                for child in children.iter_mut() {
                    if child.contains(target) {
                        return child.open_relative(target, new_view, axis, depth + 1);
                    }
                }
                Ok(false)
            }
        }
    }

    /// Remove `target` from the tree, collapsing any 1-child container into its sole child.
    /// Returns the view that should receive focus next (a sibling if available).
    fn remove_view(&mut self, target: DeskView) -> Option<DeskView> {
        if let Some(next) = self.close_tab(target) {
            return Some(next);
        }
        match self {
            Self::Leaf { .. } => None,
            Self::Container {
                shares, children, ..
            } => {
                if let Some(idx) = children
                    .iter()
                    .position(|c| matches!(c, Self::Leaf { view, .. } if *view == target))
                {
                    children.remove(idx);
                    shares.remove(idx);
                    normalize_shares(shares);
                    let next_focus = if idx > 0 {
                        children[idx - 1].views().last().copied()
                    } else {
                        children.first().and_then(|c| c.views().first().copied())
                    };
                    if children.len() == 1
                        && let Some(sole) = children.pop()
                    {
                        *self = sole;
                    }
                    return next_focus;
                }
                for child in children.iter_mut() {
                    if child.contains(target) {
                        return child.remove_view(target);
                    }
                }
                None
            }
        }
    }
}

pub fn equal_shares(n: usize) -> Vec<u16> {
    if n == 0 {
        return Vec::new();
    }
    let base = (1000 / n) as u16;
    let rem = 1000 % n;
    (0..n).map(|i| base + u16::from(i < rem)).collect()
}

fn insert_share(existing: &[u16], after_idx: usize) -> Vec<u16> {
    let n = existing.len() + 1;
    let mut out = existing.to_vec();
    // Split the focused slot's share in half if it stays above MIN_SHARE; otherwise equalise.
    if let Some(&slot) = out.get(after_idx)
        && slot >= MIN_SHARE * 2
    {
        let first = slot / 2;
        let second = slot - first;
        out[after_idx] = first;
        out.insert(after_idx + 1, second);
        return out;
    }
    equal_shares(n)
}

fn normalize_shares(shares: &mut [u16]) {
    if shares.is_empty() {
        return;
    }
    let sum: u32 = shares.iter().map(|&s| u32::from(s)).sum();
    if sum == 0 {
        let eq = equal_shares(shares.len());
        shares.copy_from_slice(&eq);
        return;
    }
    let mut assigned = 0u16;
    let last = shares.len() - 1;
    for share in &mut shares[..last] {
        let scaled = ((u32::from(*share) * 1000 + sum / 2) / sum) as u16;
        let clamped = scaled.max(1);
        *share = clamped;
        assigned = assigned.saturating_add(clamped);
    }
    shares[last] = 1000u16.saturating_sub(assigned).max(1);
}

/// A desk layout: tree of 1 to 4 views, focused leaf, and optional open EPUB hash.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub root: Node,
    pub focus: DeskView,
    #[serde(default)]
    pub book: Option<String>,
    #[serde(default, skip_serializing_if = "Screens::is_empty")]
    pub screens: Screens,
}

impl Layout {
    pub fn pair(first: DeskView, second: DeskView) -> Self {
        Self {
            root: Node::container(
                Orientation::Horizontal,
                vec![Node::leaf(first), Node::leaf(second)],
            ),
            focus: first,
            book: None,
            screens: Default::default(),
        }
    }

    pub fn valid(&self) -> bool {
        let mut seen = Vec::with_capacity(MAX_LEAVES);
        self.root.valid_depth(0, false, &mut seen)
            && self.screens.valid(&mut seen)
            && self.leaf_count() <= MAX_LEAVES
            && self.root.contains(self.focus)
            && self
                .book
                .as_ref()
                .is_none_or(|hash| hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()))
    }

    pub fn views(&self) -> Vec<DeskView> {
        let trees = self.trees().into_iter();
        trees.flat_map(|(_, tree)| tree.views()).collect()
    }

    pub fn leaf_count(&self) -> usize {
        self.trees().iter().map(|(_, tree)| tree.leaf_count()).sum()
    }

    pub fn is_multi(&self) -> bool {
        self.leaf_count() > 1
    }

    pub fn contains(&self, view: DeskView) -> bool {
        self.trees().iter().any(|(_, tree)| tree.contains(view))
    }

    pub fn focus_slot(&self) -> usize {
        self.views()
            .iter()
            .position(|&v| v == self.focus)
            .unwrap_or(0)
    }

    /// Find the nearest neighbor leaf in `direction` from `self.focus`.
    fn neighbor(
        &self,
        direction: Direction,
        actual: Option<&[(DeskView, ViewRect)]>,
    ) -> Option<DeskView> {
        let model;
        let rects = if let Some(rects) = actual {
            rects
        } else {
            // Screens side by side, by name, until sway says where they are.
            let on = |(n, (_, tree)): (i64, (&str, &Node))| {
                tree.leaf_rects(ViewRect {
                    x: n * 1000,
                    y: 0,
                    width: 1000,
                    height: 1000,
                })
            };
            model = (0..).zip(self.trees()).flat_map(on).collect::<Vec<_>>();
            &model
        };
        let (_, cur) = rects.iter().find(|(v, _)| *v == self.focus)?;
        let mut best: Option<(i64, u64, DeskView)> = None;
        for &(view, r) in rects {
            if view == self.focus {
                continue;
            }
            let (dist, cross_dist) = match direction {
                Direction::Right => {
                    if r.x < cur.x + cur.width || !overlaps(cur.y, cur.height, r.y, r.height) {
                        continue;
                    }
                    (r.x - (cur.x + cur.width), r.y.abs_diff(cur.y))
                }
                Direction::Left => {
                    if r.x + r.width > cur.x || !overlaps(cur.y, cur.height, r.y, r.height) {
                        continue;
                    }
                    (cur.x - (r.x + r.width), r.y.abs_diff(cur.y))
                }
                Direction::Down => {
                    if r.y < cur.y + cur.height || !overlaps(cur.x, cur.width, r.x, r.width) {
                        continue;
                    }
                    (r.y - (cur.y + cur.height), r.x.abs_diff(cur.x))
                }
                Direction::Up => {
                    if r.y + r.height > cur.y || !overlaps(cur.x, cur.width, r.x, r.width) {
                        continue;
                    }
                    (cur.y - (r.y + r.height), r.x.abs_diff(cur.x))
                }
            };
            let candidate = (dist, cross_dist, view);
            if best.is_none_or(|b| (candidate.0, candidate.1) < (b.0, b.1)) {
                best = Some(candidate);
            }
        }
        best.map(|(_, _, view)| view)
    }

    /// Root container orientation when the layout is a 2-view pair.
    #[cfg(test)]
    pub fn pair_orientation(&self) -> Option<Orientation> {
        match &self.root {
            Node::Container {
                orientation,
                children,
                ..
            } if children.len() == 2 && children.iter().all(|c| matches!(c, Node::Leaf { .. })) => {
                Some(*orientation)
            }
            _ => None,
        }
    }

    /// First child's permille share when the layout is a 2-view pair.
    #[cfg(test)]
    pub fn pair_ratio(&self) -> Option<u16> {
        match &self.root {
            Node::Container {
                shares, children, ..
            } if children.len() == 2
                && shares.len() == 2
                && children.iter().all(|c| matches!(c, Node::Leaf { .. })) =>
            {
                Some(shares[0])
            }
            _ => None,
        }
    }

    /// Set the first share of a 2-view root split (used for mouse divider drag).
    pub fn set_root_ratio(&mut self, ratio: u16) -> bool {
        if let Node::Container {
            shares, children, ..
        } = &mut self.root
            && children.len() == 2
            && shares.len() == 2
        {
            let clamped = ratio.clamp(MIN_SHARE, 1000 - MIN_SHARE);
            shares[0] = clamped;
            shares[1] = 1000 - clamped;
            return true;
        }
        false
    }
}

fn overlaps(a_start: i64, a_len: i64, b_start: i64, b_len: i64) -> bool {
    let a_end = a_start + a_len;
    let b_end = b_start + b_len;
    a_start < b_end && b_start < a_end
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    pub fn orientation(self) -> Orientation {
        match self {
            Self::Left | Self::Right => Orientation::Horizontal,
            Self::Up | Self::Down => Orientation::Vertical,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Open `view` beside (to the right of) the focused view.
    OpenBeside(DeskView),
    /// Open `view` below the focused view.
    OpenBelow(DeskView),
    /// Open `view` in place of the focused view.
    #[allow(dead_code)]
    ReplaceWith(DeskView),
    /// Legacy two-view alias: open beside on solo, or replace companion on a pair.
    #[allow(dead_code)]
    PairWith(DeskView),
    /// Focus the next view in tree order.
    Other,
    /// Move focus in a direction.
    FocusDirection(Direction),
    /// Swap the focused view with the next view in tree order.
    Swap,
    /// Swap the focused view with its neighbor in a direction.
    #[allow(dead_code)]
    SwapDirection(Direction),
    /// Close the focused view (refuses to close the last view).
    Close,
    /// Equalise shares across all splits in the tree.
    Equalise,
    /// Change the focused container's split orientation.
    Split(Orientation),
    /// Set a 2-child focused split to a preset ratio (500, 600, 700).
    Preset(u16),
    /// Move the divider of the focused split in `Direction`.
    Move(Direction),
    /// Toggle focus mode (fullscreen the focused view).
    Focus,
    /// Show the focused split as tabs, as a stack, or side by side.
    Show(Show),
    /// The next of those three.
    NextShow,
    /// Go to one of the four desks, counted from 0.
    Desk(usize),
    /// Take the focused view to a desk, and go there with it.
    TakeToDesk(usize),
    /// Take the focused view to the next screen.
    ToScreen,
}

impl Command {
    pub fn text(self) -> (&'static str, &'static str) {
        match self {
            Self::OpenBeside(DeskView::Write) => ("Open Write beside", ""),
            Self::OpenBeside(DeskView::Read) => ("Open read beside", ""),
            Self::OpenBeside(DeskView::Outline) => ("Open Outline beside", ""),
            Self::OpenBeside(DeskView::Study) => ("Open Study beside", ""),
            Self::OpenBeside(DeskView::Second) => ("Open the second editor beside", ""),
            Self::OpenBeside(DeskView::Help) => ("Open Help beside", ""),
            Self::OpenBeside(DeskView::Tutorial) => ("Open the tutorial beside", ""),
            Self::OpenBeside(DeskView::Music) => ("Open Music beside", ""),
            Self::OpenBeside(DeskView::Pins) => ("Open the pins beside", ""),
            Self::OpenBelow(DeskView::Write) => ("Open Write below", ""),
            Self::OpenBelow(DeskView::Read) => ("Open read below", ""),
            Self::OpenBelow(DeskView::Outline) => ("Open Outline below", ""),
            Self::OpenBelow(DeskView::Study) => ("Open Study below", ""),
            Self::OpenBelow(DeskView::Second) => ("Open the second editor below", ""),
            Self::OpenBelow(DeskView::Help) => ("Open Help below", ""),
            Self::OpenBelow(DeskView::Tutorial) => ("Open the tutorial below", ""),
            Self::OpenBelow(DeskView::Music) => ("Open Music below", ""),
            Self::OpenBelow(DeskView::Pins) => ("Open the pins below", ""),
            Self::ReplaceWith(DeskView::Write) => ("Show Write here", ""),
            Self::ReplaceWith(DeskView::Read) => ("Show read here", ""),
            Self::ReplaceWith(DeskView::Outline) => ("Show Outline here", ""),
            Self::ReplaceWith(DeskView::Study) => ("Show Study here", ""),
            Self::ReplaceWith(_) => ("Show another view here", ""),
            Self::PairWith(DeskView::Write) => ("Pair with Write", ""),
            Self::PairWith(DeskView::Read) => ("Pair with read", ""),
            Self::PairWith(DeskView::Outline) => ("Pair with Outline", ""),
            Self::PairWith(DeskView::Study) => ("Pair with Study", ""),
            Self::PairWith(_) => ("Pair with another view", ""),
            Self::Other => ("Focus next view", "Ctrl+Alt+Tab"),
            Self::FocusDirection(Direction::Left) => ("Focus view left", "Ctrl+Alt+Left"),
            Self::FocusDirection(Direction::Right) => ("Focus view right", "Ctrl+Alt+Right"),
            Self::FocusDirection(Direction::Up) => ("Focus view up", "Ctrl+Alt+Up"),
            Self::FocusDirection(Direction::Down) => ("Focus view down", "Ctrl+Alt+Down"),
            Self::Swap => ("Swap with next view", "Ctrl+Alt+S"),
            Self::SwapDirection(Direction::Left) => ("Swap with view left", ""),
            Self::SwapDirection(Direction::Right) => ("Swap with view right", ""),
            Self::SwapDirection(Direction::Up) => ("Swap with view up", ""),
            Self::SwapDirection(Direction::Down) => ("Swap with view down", ""),
            Self::Close => ("Close this view", ""),
            Self::Equalise => ("Equalise views", "Ctrl+Alt+E"),
            Self::Split(Orientation::Horizontal) => ("Split left-right", ""),
            Self::Split(Orientation::Vertical) => ("Split top-bottom", ""),
            Self::Preset(500) => ("Set split to 50:50", ""),
            Self::Preset(600) => ("Set split to 60:40", ""),
            Self::Preset(_) => ("Set split to 70:30", ""),
            Self::Move(Direction::Left) => ("Move divider left", "Ctrl+Alt+Shift+Left"),
            Self::Move(Direction::Right) => ("Move divider right", "Ctrl+Alt+Shift+Right"),
            Self::Move(Direction::Up) => ("Move divider up", "Ctrl+Alt+Shift+Up"),
            Self::Move(Direction::Down) => ("Move divider down", "Ctrl+Alt+Shift+Down"),
            Self::Focus => ("Toggle focus mode", "Ctrl+D"),
            Self::Show(Show::Tabs) => ("Show as tabs", "Ctrl+Alt+T"),
            Self::Show(Show::Stack) => ("Show as a stack", "Ctrl+Alt+T"),
            Self::Show(Show::Split) | Self::NextShow => ("Show side by side", "Ctrl+Alt+T"),
            Self::ToScreen => ("Take this view to the next screen", "Super+Ctrl+Tab"),
            Self::Desk(0) => ("Go to desk 1", "Super+Ctrl+1"),
            Self::Desk(1) => ("Go to desk 2", "Super+Ctrl+2"),
            Self::Desk(2) => ("Go to desk 3", "Super+Ctrl+3"),
            Self::Desk(_) => ("Go to desk 4", "Super+Ctrl+4"),
            Self::TakeToDesk(0) => ("Take this view to desk 1", "Super+Ctrl+Shift+1"),
            Self::TakeToDesk(1) => ("Take this view to desk 2", "Super+Ctrl+Shift+2"),
            Self::TakeToDesk(2) => ("Take this view to desk 3", "Super+Ctrl+Shift+3"),
            Self::TakeToDesk(_) => ("Take this view to desk 4", "Super+Ctrl+Shift+4"),
        }
    }

    pub fn from_key(key: KeyEvent) -> Option<Self> {
        let ctrl_alt = KeyModifiers::CONTROL | KeyModifiers::ALT;
        let ctrl_alt_shift = ctrl_alt | KeyModifiers::SHIFT;
        let desk = KeyModifiers::SUPER | KeyModifiers::CONTROL;
        if key.modifiers == desk && key.code == KeyCode::Tab {
            return Some(Self::ToScreen);
        }
        if key.modifiers.contains(desk) {
            let KeyCode::Char(digit @ '1'..='4') = key.code else {
                return None;
            };
            let n = digit as usize - '1' as usize;
            return match key.modifiers.difference(desk) {
                KeyModifiers::NONE => Some(Self::Desk(n)),
                KeyModifiers::SHIFT => Some(Self::TakeToDesk(n)),
                _ => None,
            };
        }
        if key.modifiers == ctrl_alt {
            return Some(match key.code {
                KeyCode::Tab => Self::Other,
                KeyCode::Char('s' | 'S') => Self::Swap,
                KeyCode::Char('e' | 'E') => Self::Equalise,
                KeyCode::Char('t' | 'T') => Self::NextShow,
                KeyCode::Left => Self::FocusDirection(Direction::Left),
                KeyCode::Right => Self::FocusDirection(Direction::Right),
                KeyCode::Up => Self::FocusDirection(Direction::Up),
                KeyCode::Down => Self::FocusDirection(Direction::Down),
                _ => return None,
            });
        }
        if key.modifiers == ctrl_alt_shift {
            return Some(match key.code {
                KeyCode::Left => Self::Move(Direction::Left),
                KeyCode::Right => Self::Move(Direction::Right),
                KeyCode::Up => Self::Move(Direction::Up),
                KeyCode::Down => Self::Move(Direction::Down),
                _ => return None,
            });
        }
        None
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Solo,
    /// Multi-view tiled layout (2 to 4 views). Kept named `Pair` for compatibility
    /// with untouched callers while representing any N-view tiled layout.
    Pair,
    Focus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingScreenEdit {
    pub command: Command,
    pub view: DeskView,
    pub setup: String,
}

#[derive(Default)]
pub struct State {
    pub available: bool,
    pub saved: Option<Layout>,
    pub mode: Mode,
    pub pending: bool,
    // Retry the confirmed record independently of any compositor request.
    // Includes both book-only changes and failed placement saves.
    pub(crate) book_save_pending: bool,
    pub outline_ready: bool,
    pub setup_key: String,
    pub check_screens_before_edit: bool,
    pub edits_waiting_for_screens: Vec<PendingScreenEdit>,
    confirmed_rects: Option<(Node, Vec<(DeskView, ViewRect)>)>,
    project: PathBuf,
    #[cfg(test)]
    record_dir: Option<PathBuf>,
    persisted: Option<Layout>,
    desks: Desks,
    persisted_desks: Desks,
    /// The screen with the keyboard, as sway last said.
    pub(crate) on: String,
    /// The desks as they were before a change that sway hasn't shown yet.
    desks_before: Option<Desks>,
    imported: bool,
    explained: bool,
}

impl State {
    #[cfg(test)]
    pub(crate) fn set_record_dir(&mut self, dir: PathBuf) {
        self.record_dir = Some(dir);
    }

    fn record_dir(&self) -> PathBuf {
        #[cfg(test)]
        return self
            .record_dir
            .clone()
            .expect("desk test needs a private record directory");
        #[cfg(not(test))]
        grimoire_core::paths::data_dir()
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn confirm_rects(&mut self, layout: &Layout, rects: Vec<(DeskView, ViewRect)>) {
        self.confirmed_rects = Some((layout.root.clone(), rects));
    }

    pub(crate) fn clear_confirmed_rects(&mut self) {
        self.confirmed_rects = None;
    }

    pub(crate) fn active_setup(&self) -> &str {
        if self.setup_key.is_empty() {
            DEFAULT_SETUP
        } else {
            &self.setup_key
        }
    }

    pub(crate) fn queue_screen_edit(&mut self, command: Command, view: DeskView) {
        self.edits_waiting_for_screens.push(PendingScreenEdit {
            command,
            view,
            setup: self.active_setup().to_owned(),
        });
    }

    pub fn project_is(&self, root: &Path) -> bool {
        self.project == root
    }

    pub(crate) fn project_setup_is(&self, root: &Path, setup: &str) -> bool {
        self.project_is(root) && self.active_setup() == setup
    }

    /// The views on the screen, the one with the keyboard among them.
    pub(crate) fn shown(&self, current: DeskView) -> Vec<DeskView> {
        match &self.saved {
            Some(layout) if self.mode == Mode::Pair && layout.contains(current) => layout.views(),
            _ => vec![current],
        }
    }

    pub fn use_project(&mut self, root: &Path, setup: String) -> bool {
        if self.project_setup_is(root, &setup) {
            return false;
        }
        self.setup_key = setup;
        let dir = self.record_dir();
        self.use_project_records(
            root,
            &layout_path(&dir, root),
            &legacy_pair_path(&dir, root),
        );
        true
    }

    fn use_project_records(&mut self, root: &Path, path: &Path, legacy: &Path) {
        self.project = root.to_owned();
        self.clear_confirmed_rects();
        self.outline_ready = false;
        let record = read_record(path);
        let kept = match &record {
            Ok(Some(record)) => record_desks(record, self.active_setup()),
            _ => None,
        };
        (self.persisted, self.persisted_desks) = match kept {
            Some((layout, desks)) => (Some(layout), desks),
            None => (None, Desks::default()),
        };
        self.desks.clone_from(&self.persisted_desks);
        self.desks_before = None;
        self.saved = match record {
            Ok(None) => load_legacy_pair(legacy),
            _ => self.persisted.clone(),
        };
        self.imported = self.saved.is_some() && self.persisted.is_none();
        self.book_save_pending = false;
        self.mode = if self.available && self.saved.as_ref().is_some_and(Layout::is_multi) {
            Mode::Pair
        } else {
            Mode::Solo
        };
        self.pending = self.mode == Mode::Pair;
    }

    pub fn confirmation(&mut self) -> io::Result<()> {
        self.confirm_record(&layout_path(&self.record_dir(), &self.project))
    }

    fn confirm_record(&mut self, path: &Path) -> io::Result<()> {
        self.pending = false;
        self.desks_before = None;
        if self.imported || self.saved != self.persisted || self.desks != self.persisted_desks {
            self.book_save_pending = true;
            save_desks(path, self.active_setup(), self.saved.as_ref(), &self.desks)?;
            self.persisted.clone_from(&self.saved);
            self.persisted_desks.clone_from(&self.desks);
            self.imported = false;
        }
        self.book_save_pending = false;
        Ok(())
    }

    pub fn failed(&mut self) {
        self.clear_confirmed_rects();
        self.pending = false;
        self.book_save_pending = false;
        self.mode = Mode::Solo;
        self.saved.clone_from(&self.persisted);
        self.desks.clone_from(&self.persisted_desks);
        self.desks_before = None;
    }

    pub(crate) fn remember_book(&mut self, book: Option<String>) {
        if let Some(layout) = &mut self.saved
            && layout.book != book
        {
            layout.book = book;
            self.book_save_pending = true;
        }
    }

    pub(crate) fn cancel_openings_on_view_change(&mut self, current: DeskView, view: DeskView) {
        if current != view {
            self.edits_waiting_for_screens
                .retain(|edit| edit.command == Command::Close);
        }
    }

    pub fn switch(&mut self, current: DeskView, view: DeskView) -> bool {
        if !self.available {
            return false;
        }
        self.cancel_openings_on_view_change(current, view);
        if let Some(layout) = &mut self.saved
            && layout.holds(view)
        {
            if self.mode == Mode::Solo && layout.is_multi() {
                self.mode = Mode::Pair;
            }
            if !self.pending && current == view && layout.focus == view {
                return false;
            }
            layout.go_to(view);
            self.pending = true;
            return true;
        }
        if let Some(desk) = self.desk_with(view)
            && self.go_to_desk(desk, current).is_ok()
        {
            if let Some(layout) = &mut self.saved {
                layout.go_to(view);
            }
            return true;
        }
        if self.mode != Mode::Solo {
            self.clear_confirmed_rects();
            self.mode = Mode::Solo;
            self.pending = true;
        }
        false
    }

    /// Commands for the View › Open a view submenu: Open … beside and Open … below
    /// for the main views that are not open yet, and Open … beside for the others. That is as
    /// many as a menu has room for: Ctrl-K has the rest.
    pub fn open_choices(&self, current: DeskView) -> Vec<Command> {
        let mut rows = self.openings(current);
        rows.retain(
            |row| !matches!(row, Command::OpenBelow(view) if !DeskView::MAIN.contains(view)),
        );
        rows
    }

    fn openings(&self, current: DeskView) -> Vec<Command> {
        if !self.available {
            return Vec::new();
        }
        let open_views = self
            .saved
            .as_ref()
            .filter(|layout| layout.contains(current))
            .map(Layout::all_views)
            .unwrap_or_else(|| vec![current]);
        let mut rows = Vec::new();
        for &view in &DeskView::ALL {
            let command = Command::OpenBeside(view);
            if !open_views.contains(&view) && self.check_open(command, current).is_ok() {
                rows.push(command);
            }
        }
        for &view in &DeskView::ALL {
            let command = Command::OpenBelow(view);
            if !open_views.contains(&view) && self.check_open(command, current).is_ok() {
                rows.push(command);
            }
        }
        rows
    }

    /// Commands for the View › Arrange views submenu (shown when two or more views are open).
    /// Leaves out split presets when the focused split cannot take them.
    pub fn arrange_choices(&self, current: DeskView) -> Vec<Command> {
        if self.available && self.alone_with_tabs(current) {
            return self.choices_alone();
        }
        if !self.available || self.mode == Mode::Solo {
            return Vec::new();
        }
        let Some(layout) = &self.saved else {
            return Vec::new();
        };
        if !layout.is_multi() {
            return Vec::new();
        }
        let mut rows = vec![
            Command::Other,
            Command::Swap,
            Command::Equalise,
            Command::Split(Orientation::Horizontal),
            Command::Split(Orientation::Vertical),
        ];
        if layout.root.preset_depth(layout.focus).is_some() {
            rows.extend([
                Command::Preset(500),
                Command::Preset(600),
                Command::Preset(700),
            ]);
        }
        rows.extend(self.show_choice());
        rows.push(Command::Close);
        rows
    }

    /// With one tile on the screen and views behind the one in front.
    fn choices_alone(&self) -> Vec<Command> {
        let mut rows = vec![Command::Other];
        rows.extend(self.show_choice());
        rows.push(Command::Close);
        rows
    }

    /// All graphical desk commands for Find anything (Ctrl-K), including the four focus
    /// directions and four divider moves that stay on keys and Ctrl-K rather than the View menu.
    pub fn choices(&self, current: DeskView) -> Vec<Command> {
        if !self.available {
            return Vec::new();
        }
        let mut rows = self.openings(current);
        rows.extend(self.desk_choices());
        if self.alone_with_tabs(current) {
            rows.extend(self.choices_alone());
        }
        if self.mode != Mode::Solo
            && let Some(layout) = &self.saved
            && layout.is_multi()
        {
            rows.extend([
                Command::Other,
                Command::FocusDirection(Direction::Left),
                Command::FocusDirection(Direction::Right),
                Command::FocusDirection(Direction::Up),
                Command::FocusDirection(Direction::Down),
                Command::Swap,
                Command::Equalise,
                Command::Close,
                Command::Split(Orientation::Horizontal),
                Command::Split(Orientation::Vertical),
            ]);
            if layout.root.preset_depth(layout.focus).is_some() {
                rows.extend([
                    Command::Preset(500),
                    Command::Preset(600),
                    Command::Preset(700),
                ]);
            }
            for direction in [
                Direction::Left,
                Direction::Right,
                Direction::Up,
                Direction::Down,
            ] {
                if layout.root.divider_depth(layout.focus, direction).is_some() {
                    rows.push(Command::Move(direction));
                }
            }
            rows.extend(self.show_choice());
            rows.push(Command::Focus);
        }
        rows
    }

    pub fn command(&mut self, command: Command, current: DeskView) -> Option<&'static str> {
        if !self.available {
            return if std::mem::replace(&mut self.explained, true) {
                None
            } else {
                Some(UNAVAILABLE)
            };
        }
        if let Err(why) = self.check_other_desk(command) {
            return Some(why);
        }
        let alone_with_tabs = if command == Command::Close {
            self.mode == Mode::Solo
                && self
                    .saved
                    .as_ref()
                    .is_some_and(|layout| !layout.is_multi() && layout.tabs(current).is_some())
        } else {
            self.alone_with_tabs(current)
        };
        if command == Command::Close && self.mode == Mode::Solo && !alone_with_tabs {
            return Some(CANNOT_CLOSE_LAST);
        }
        match command {
            Command::ToScreen => return self.take_to_next_screen(current),
            Command::OpenBeside(other) => {
                return self.open_adjacent(current, other, Orientation::Horizontal);
            }
            Command::OpenBelow(other) => {
                return self.open_adjacent(current, other, Orientation::Vertical);
            }
            Command::ReplaceWith(other) => {
                if current == other {
                    return None;
                }
                if let Some(layout) = &mut self.saved
                    && layout.is_multi()
                {
                    if layout.go_to(other) {
                        self.pending = true;
                        return None;
                    }
                    if layout.root.replace_view(current, other) {
                        layout.focus = other;
                        self.pending = true;
                    }
                }
                return None;
            }
            Command::PairWith(other) => {
                if current == other {
                    return None;
                }
                if let Some(layout) = &mut self.saved
                    // On another screen it has a place already.
                    && (layout.root.contains(other) || !layout.contains(other))
                    && let Node::Container { children, .. } = &mut layout.root
                    && children.len() == 2
                    && children
                        .iter()
                        .all(|c| matches!(c, Node::Leaf { tabs: None, .. }))
                    && let Some(slot) = children
                        .iter()
                        .position(|c| matches!(c, Node::Leaf { view, .. } if *view == current))
                {
                    children[1 - slot] = Node::leaf(other);
                    layout.focus = current;
                    self.mode = Mode::Pair;
                    self.pending = true;
                    return None;
                }
                return self.open_adjacent(current, other, Orientation::Horizontal);
            }
            _ => {}
        }

        let Some(layout) = &mut self.saved else {
            return if command == Command::Close {
                Some(CANNOT_CLOSE_LAST)
            } else {
                None
            };
        };
        if !layout.is_multi() && !alone_with_tabs {
            return if command == Command::Close {
                Some(CANNOT_CLOSE_LAST)
            } else {
                None
            };
        }

        let mut changed = true;
        let mut refused = None;
        let rects = self
            .confirmed_rects
            .as_ref()
            .filter(|(root, _)| self.mode == Mode::Pair && root == &layout.root)
            .map(|(_, rects)| rects.as_slice());
        match command {
            Command::Other => {
                let views = layout.all_views();
                let at = views.iter().position(|&view| view == layout.focus);
                layout.go_to(views[at.map_or(0, |at| (at + 1) % views.len())]);
            }
            Command::FocusDirection(dir) => {
                if let Some(next) = layout.neighbor(dir, rects) {
                    layout.go_to(next);
                } else {
                    changed = false;
                }
            }
            Command::Swap => {
                let views = layout.views();
                let next = (layout.focus_slot() + 1) % views.len();
                let a = layout.focus;
                let b = views[next];
                if a != b {
                    layout.swap(a, b);
                    self.confirmed_rects = None;
                } else {
                    changed = false;
                }
            }
            Command::SwapDirection(dir) => {
                if let Some(other) = layout.neighbor(dir, rects) {
                    layout.swap(layout.focus, other);
                    self.confirmed_rects = None;
                } else {
                    changed = false;
                }
            }
            Command::Close => {
                let focused = layout.focus;
                if layout.holds(current) && layout.remove(current).is_some() {
                    self.confirmed_rects = None;
                    if focused != current {
                        layout.go_to(focused);
                    }
                    if !layout.holds(DeskView::Read) {
                        layout.book = None;
                    }
                    if !layout.is_multi() {
                        self.mode = Mode::Solo;
                    }
                } else {
                    return Some(CANNOT_CLOSE_LAST);
                }
            }
            Command::Equalise => {
                layout.root.equalise();
            }
            Command::Split(orientation) => {
                changed = layout
                    .root
                    .set_focused_orientation(layout.focus, orientation);
            }
            Command::Preset(ratio) => {
                changed = layout.root.set_focused_preset(layout.focus, ratio);
            }
            Command::Move(direction) => {
                #[cfg(target_os = "linux")]
                let geometry = self
                    .confirmed_rects
                    .as_ref()
                    .filter(|(root, _)| {
                        self.mode == Mode::Pair && root.same_split_tree(&layout.root)
                    })
                    .map(|(root, rects)| (rects.as_slice(), root == &layout.root));
                #[cfg(not(target_os = "linux"))]
                let geometry = None;
                changed = layout.root.move_divider(
                    layout.focus,
                    direction,
                    50,
                    geometry,
                    self.check_screens_before_edit,
                );
            }
            Command::Focus => {
                self.confirmed_rects = None;
                self.mode = if self.mode == Mode::Focus {
                    Mode::Pair
                } else {
                    Mode::Focus
                };
            }
            Command::Show(_) | Command::NextShow => {
                let show = match command {
                    Command::Show(show) => show,
                    _ => layout.showing().next(),
                };
                let result = layout.show(show).or_else(|limit| {
                    refused = Some(limit);
                    layout.show(show.next())
                });
                changed = result.unwrap_or(false);
                if changed && !layout.is_multi() {
                    self.mode = Mode::Solo;
                }
            }
            Command::OpenBeside(_)
            | Command::OpenBelow(_)
            | Command::ReplaceWith(_)
            | Command::PairWith(_)
            | Command::Desk(_)
            | Command::TakeToDesk(_)
            | Command::ToScreen => return None,
        }

        if !changed {
            return refused;
        }
        if self.mode == Mode::Solo && self.saved.as_ref().is_some_and(Layout::is_multi) {
            self.mode = Mode::Pair;
        }
        self.pending = true;
        refused
    }

    fn open_adjacent(
        &mut self,
        current: DeskView,
        other: DeskView,
        axis: Orientation,
    ) -> Option<&'static str> {
        match self.proposed_open(current, other, axis) {
            Ok(Some(layout)) => {
                self.saved = Some(layout);
                self.mode = Mode::Pair;
                self.pending = true;
                None
            }
            Ok(None) => None,
            Err(msg) => Some(msg),
        }
    }

    pub fn check_open(&self, command: Command, current: DeskView) -> Result<(), &'static str> {
        self.check_other_desk(command)?;
        let (other, axis) = match command {
            Command::OpenBeside(other) => (other, Orientation::Horizontal),
            Command::OpenBelow(other) => (other, Orientation::Vertical),
            _ => return Ok(()),
        };
        self.proposed_open(current, other, axis).map(|_| ())
    }

    fn check_other_desk(&self, command: Command) -> Result<(), &'static str> {
        if let Command::OpenBeside(view)
        | Command::OpenBelow(view)
        | Command::ReplaceWith(view)
        | Command::PairWith(view) = command
            && self.desk_with(view).is_some()
        {
            return Err("That view is on another desk.");
        }
        Ok(())
    }

    fn proposed_open(
        &self,
        current: DeskView,
        other: DeskView,
        axis: Orientation,
    ) -> Result<Option<Layout>, &'static str> {
        if current == other {
            return Ok(None);
        }
        if let Some(layout) = &self.saved
            && layout.arranged()
            && layout.contains(current)
        {
            let mut layout = layout.clone();
            layout.turn_to(current);
            if layout.go_to(other) {
                return Ok(Some(layout));
            }
            if layout.leaf_count() >= MAX_LEAVES {
                return Err(LIMIT_VIEWS);
            }
            if layout.root.open_relative(current, other, axis, 0)? {
                layout.focus = current;
                return Ok(Some(layout));
            }
            Ok(None)
        } else {
            let mut layout = Layout::pair(current, other);
            if axis == Orientation::Vertical
                && let Node::Container { orientation, .. } = &mut layout.root
            {
                *orientation = Orientation::Vertical;
            }
            Ok(Some(layout))
        }
    }

    pub fn drag(&mut self, ratio: u16) {
        if let Some(layout) = &mut self.saved
            && layout.set_root_ratio(ratio)
        {
            self.pending = true;
        }
    }
}

/// Build a canonical screen-setup key from `(output_name, width, height)` tuples.
pub fn format_setup_key(outputs: &[(String, u32, u32)]) -> String {
    if outputs.is_empty() {
        return DEFAULT_SETUP.to_owned();
    }
    let mut parts: Vec<String> = outputs
        .iter()
        .map(|(name, w, h)| format!("{name}:{w}x{h}"))
        .collect();
    parts.sort();
    parts.join("+")
}

#[derive(Serialize, Deserialize)]
struct Record {
    version: u8,
    /// The desk in front.
    setups: BTreeMap<String, Option<Layout>>,
    /// Its number and the desks behind it. RC36 doesn't read these.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    desks: BTreeMap<String, Desks>,
    /// The most recently saved setup, used when there is no exact screen match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<String>,
    /// Oldest to newest, by save. Records made before this list still have `last`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recent: Vec<String>,
}

/// Legacy `desk-pairs/<key>.json` record format from earlier rc36 builds.
#[derive(Deserialize)]
struct LegacyPair {
    views: [DeskView; 2],
    orientation: Orientation,
    ratio: u16,
    focus: DeskView,
    book: Option<String>,
}

#[derive(Deserialize)]
struct LegacyPairRecord {
    version: u8,
    pair: Option<LegacyPair>,
}

fn project_key(root: &Path) -> String {
    grimoire_core::projects_shelf::project_id_of(root).unwrap_or_else(|| {
        let path = root.canonicalize().unwrap_or_else(|_| root.to_owned());
        format!("{:x}", Sha256::digest(path.as_os_str().as_encoded_bytes()))
    })
}

fn layout_path(dir: &Path, root: &Path) -> PathBuf {
    dir.join("desk-layouts")
        .join(format!("{}.json", project_key(root)))
}

fn legacy_pair_path(dir: &Path, root: &Path) -> PathBuf {
    dir.join("desk-pairs")
        .join(format!("{}.json", project_key(root)))
}

fn open_regular_no_follow(path: &Path) -> io::Result<Option<std::fs::File>> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    {
        match std::fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return Err(io::Error::other("desk layout record is not a regular file")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
            return Err(io::Error::other("desk layout record is not a regular file"));
        }
        Err(error) => return Err(error),
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("desk layout record is not a regular file"));
    }
    Ok(Some(file))
}

fn read_record(path: &Path) -> io::Result<Option<Record>> {
    let Some(file) = open_regular_no_follow(path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take((MAX_RECORD_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_RECORD_BYTES {
        return Err(io::Error::other("desk layout record exceeds 16 KiB"));
    }
    let record: Record = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
    if record.version != 1 {
        return Err(io::Error::other("unsupported desk layout record version"));
    }
    Ok(Some(record))
}

#[cfg(test)]
fn load_record(path: &Path, setup_key: &str) -> Option<Layout> {
    record_desks(&read_record(path).ok()??, setup_key).map(|(layout, _)| layout)
}

fn record_desks(record: &Record, setup_key: &str) -> Option<(Layout, Desks)> {
    let exact = Some(setup_key).filter(|&key| key != DEFAULT_SETUP);
    let (key, layout) = [exact, record.last.as_deref(), Some(DEFAULT_SETUP)]
        .into_iter()
        .flatten()
        .find_map(|key| record.setups.get_key_value(key))?;
    let mut layout = layout.clone().filter(Layout::valid)?;
    let desks = record.desks.get(key).filter(|desks| desks.valid(&layout));
    let mut desks = desks.cloned().unwrap_or_default();
    if setup_key != DEFAULT_SETUP {
        layout.fit(setup_key);
        desks.fit(setup_key);
    }
    Some((layout, desks))
}

fn load_legacy_pair(path: &Path) -> Option<Layout> {
    let file = open_regular_no_follow(path).ok()??;
    let mut bytes = Vec::new();
    file.take(1025).read_to_end(&mut bytes).ok()?;
    if bytes.len() > 1024 {
        return None;
    }
    let record: LegacyPairRecord = serde_json::from_slice(&bytes).ok()?;
    if record.version != 1 {
        return None;
    }
    let pair = record.pair?;
    if pair.views[0] == pair.views[1]
        || !pair.views.contains(&pair.focus)
        || !(1..1000).contains(&pair.ratio)
    {
        return None;
    }
    let layout = Layout {
        root: Node::Container {
            orientation: pair.orientation,
            display: DisplayMode::Split,
            shares: vec![pair.ratio, 1000 - pair.ratio],
            children: vec![Node::leaf(pair.views[0]), Node::leaf(pair.views[1])],
        },
        focus: pair.focus,
        book: pair.book,
        screens: Screens::default(),
    };
    layout.valid().then_some(layout)
}

#[cfg(test)]
fn save_record(path: &Path, setup_key: &str, layout: Option<&Layout>) -> io::Result<()> {
    save_desks(path, setup_key, layout, &Desks::default())
}

fn save_desks(
    path: &Path,
    setup_key: &str,
    layout: Option<&Layout>,
    desks: &Desks,
) -> io::Result<()> {
    let mut record = read_record(path)?.unwrap_or_else(|| Record {
        version: 1,
        setups: BTreeMap::new(),
        desks: BTreeMap::new(),
        last: None,
        recent: Vec::new(),
    });
    let mut recent: Vec<_> = record
        .setups
        .keys()
        .filter(|key| !record.recent.contains(key))
        .cloned()
        .collect();
    for key in record.recent.into_iter().chain(record.last) {
        if record.setups.contains_key(&key) {
            recent.retain(|old| old != &key);
            recent.push(key);
        }
    }
    recent.retain(|key| key != setup_key);
    recent.push(setup_key.to_owned());
    record.recent = recent;
    record.last = Some(setup_key.to_owned());
    record.setups.insert(setup_key.to_owned(), layout.cloned());
    if desks.only_one() {
        record.desks.remove(setup_key);
    } else {
        record.desks.insert(setup_key.to_owned(), desks.clone());
    }
    let bytes = loop {
        let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
        if bytes.len() <= MAX_RECORD_BYTES {
            break bytes;
        }
        if record.recent.len() == 1 {
            return Err(io::Error::other("desk layout record exceeds 16 KiB"));
        }
        let oldest = record.recent.remove(0);
        record.setups.remove(&oldest);
        record.desks.remove(&oldest);
    };
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("invalid desk layout path"))?;
    std::fs::create_dir_all(dir)?;
    grimoire_core::atomic::write_io(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desk_round3_closing_read_clears_the_saved_epub() {
        for (close, expected) in [
            (DeskView::Read, None),
            (DeskView::Write, Some("a".repeat(64))),
        ] {
            let mut state = three_across();
            let layout = state.saved.as_mut().unwrap();
            layout.focus = close;
            layout.book = Some("a".repeat(64));
            assert_eq!(state.command(Command::Close, close), None);
            let layout = state.saved.unwrap();
            assert_eq!(layout.leaf_count(), 2);
            assert_eq!(layout.book, expected);
        }
    }

    fn three_across() -> State {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::OpenBeside(DeskView::Read), DeskView::Write);
        state.command(Command::OpenBeside(DeskView::Outline), DeskView::Write);
        state
    }

    #[test]
    fn desk_round2_presets_require_a_two_child_split() {
        let mut state = three_across();
        let rows = state.choices(DeskView::Write);
        assert!(!rows.contains(&Command::Preset(600)));
        assert!(rows.contains(&Command::Split(Orientation::Vertical)));
        state.command(Command::Close, DeskView::Write);
        assert!(
            state
                .choices(DeskView::Read)
                .contains(&Command::Preset(600))
        );
    }

    #[test]
    fn desk_round7_choices_omit_a_split_that_exceeds_nesting() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::OpenBeside(DeskView::Read), DeskView::Write);
        state.command(Command::OpenBelow(DeskView::Outline), DeskView::Read);
        let beside = Command::OpenBeside(DeskView::Study);
        let below = Command::OpenBelow(DeskView::Study);
        assert!(state.check_open(beside, DeskView::Read).is_err());
        assert!(state.check_open(below, DeskView::Read).is_ok());
        let choices = state.choices(DeskView::Read);
        assert!(choices.contains(&below));
        assert!(!choices.contains(&beside));
        state.switch(DeskView::Read, DeskView::Study);
        assert_eq!(state.mode, Mode::Solo);
        assert!(
            state
                .choices(DeskView::Study)
                .contains(&Command::OpenBeside(DeskView::Write))
        );
    }

    #[test]
    fn desk_round2_divider_choices_follow_the_focused_view_axes() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::OpenBeside(DeskView::Read), DeskView::Write);
        assert!(
            !state
                .choices(DeskView::Write)
                .contains(&Command::Move(Direction::Up))
        );
        state.command(Command::OpenBelow(DeskView::Outline), DeskView::Read);
        let rows = state.choices(DeskView::Read);
        assert!(rows.contains(&Command::Move(Direction::Up)));
        assert!(rows.contains(&Command::Move(Direction::Right)));
    }

    #[test]
    fn desk_round2_full_record_still_saves_the_current_setup() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("layout.json");
        let mut layout = three_across().saved.unwrap();
        layout.book = Some("a".repeat(64));
        for n in 0..64 {
            let setup = format!("screen-{n:02}:1600x900");
            save_record(&path, &setup, Some(&layout)).unwrap();
            assert_eq!(load_record(&path, &setup), Some(layout.clone()));
        }
        assert!(std::fs::metadata(&path).unwrap().len() <= MAX_RECORD_BYTES as u64);
        let record: Record = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(record.setups.contains_key("screen-62:1600x900"));
    }

    #[test]
    fn desk_round8_current_and_legacy_records_use_the_fixture() {
        let dir = tempfile::tempdir().unwrap();
        let profile = dir.path().join("profile");
        let project = dir.path().join("project");
        let mut state = State::default();
        state.set_record_dir(profile.clone());
        assert_eq!(state.record_dir(), profile);

        let legacy = legacy_pair_path(&profile, &project);
        std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        std::fs::write(
            &legacy,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":500,"focus":"write","book":null}}"#,
        )
        .unwrap();
        state.use_project(&project, DEFAULT_SETUP.into());
        assert_eq!(
            state.saved,
            Some(Layout::pair(DeskView::Write, DeskView::Read))
        );
        state.confirmation().unwrap();
        assert!(layout_path(&profile, &project).is_file());
        assert!(legacy.is_file());
    }

    #[test]
    fn desk_round2_solo_close_cannot_change_a_hidden_layout() {
        let mut state = three_across();
        state.switch(DeskView::Write, DeskView::Study);
        let before = state.saved.clone();
        assert_eq!(
            state.command(Command::Close, DeskView::Study),
            Some(CANNOT_CLOSE_LAST)
        );
        assert_eq!(state.saved, before);
        assert_eq!(state.mode, Mode::Solo);
        assert!(!state.choices(DeskView::Study).contains(&Command::Close));
    }

    #[test]
    fn desk_round2_inner_divider_at_its_limit_leaves_outer_divider_in_place() {
        let mut root = Node::container(
            Orientation::Horizontal,
            vec![
                Node::leaf(DeskView::Write),
                Node::container(
                    Orientation::Horizontal,
                    vec![Node::leaf(DeskView::Read), Node::leaf(DeskView::Outline)],
                ),
            ],
        );
        assert!(root.set_focused_preset(DeskView::Read, 900));
        let before = root.clone();
        assert!(!root.move_divider(DeskView::Read, Direction::Right, 50, None, false));
        assert_eq!(root, before);
        assert!(root.move_divider(DeskView::Read, Direction::Left, 50, None, false));
    }

    #[test]
    fn rc36_cr214_045_close_save_retries_without_another_layout_request() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("layout.json");
        let legacy = tmp.path().join("legacy.json");
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.use_project_records(tmp.path(), &path, &legacy);
        state.command(Command::OpenBeside(DeskView::Read), DeskView::Write);
        state.confirm_record(&path).unwrap();
        state.command(Command::Close, DeskView::Write);
        assert!(state.confirm_record(&path.join("blocked")).is_err());
        assert!(!state.pending);
        assert!(state.book_save_pending);
        state.confirm_record(&path).unwrap();
        assert!(!state.book_save_pending);
        state.use_project_records(tmp.path(), &path, &legacy);
        assert_eq!(state.mode, Mode::Solo);
        assert_eq!(state.saved.unwrap().views(), [DeskView::Read]);
    }

    #[test]
    fn desk_round2_explicit_close_persists_the_surviving_view() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("layout.json");
        let legacy = tmp.path().join("legacy.json");
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.use_project_records(tmp.path(), &path, &legacy);
        state.command(Command::OpenBeside(DeskView::Read), DeskView::Write);
        assert!(state.command(Command::Close, DeskView::Write).is_none());
        state.confirm_record(&path).unwrap();
        state.use_project_records(tmp.path(), &path, &legacy);
        assert_eq!(state.mode, Mode::Solo);
        assert_eq!(state.saved.unwrap().views(), [DeskView::Read]);
    }

    #[test]
    fn desk_round2_unmergeable_existing_record_is_preserved() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("layout.json");
        for bytes in [b"bad JSON".as_slice(), br#"{"version":2,"setups":{}}"#] {
            std::fs::write(&path, bytes).unwrap();
            assert!(
                save_record(
                    &path,
                    "dock",
                    Some(&Layout::pair(DeskView::Write, DeskView::Read))
                )
                .is_err()
            );
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn desk_review_legacy_divider_only_moves_in_the_requested_direction() {
        for (ratio, toward_limit, toward_middle, expected) in [
            (50, Direction::Left, Direction::Right, 100),
            (950, Direction::Right, Direction::Left, 900),
        ] {
            let mut layout = Layout::pair(DeskView::Write, DeskView::Read);
            let Node::Container { shares, .. } = &mut layout.root else {
                unreachable!();
            };
            *shares = vec![ratio, 1000 - ratio];
            assert!(
                !layout
                    .root
                    .move_divider(DeskView::Write, toward_limit, 50, None, false)
            );
            assert_eq!(layout.pair_ratio(), Some(ratio));
            assert!(
                layout
                    .root
                    .move_divider(DeskView::Write, toward_middle, 50, None, false)
            );
            assert_eq!(layout.pair_ratio(), Some(expected));
        }
    }

    #[cfg(unix)]
    #[test]
    fn desk_round7_legacy_pair_requires_a_missing_current_record() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy = tmp.path().join("legacy.json");
        std::fs::write(
            &legacy,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":600,"focus":"read","book":null}}"#,
        )
        .unwrap();
        let blocked = tmp.path().join("blocked");
        std::fs::write(&blocked, "").unwrap();
        let path = blocked.join("desk.json");
        assert_ne!(
            std::fs::symlink_metadata(&path).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
        let mut state = State::default();
        state.use_project_records(tmp.path(), &path, &legacy);
        assert!(state.saved.is_none());
        assert!(!state.imported);
        state.use_project_records(tmp.path(), &tmp.path().join("absent.json"), &legacy);
        assert_eq!(state.saved.as_ref().unwrap().pair_ratio(), Some(600));
        assert!(state.imported);
    }

    #[test]
    fn desk_review_first_confirmed_legacy_restore_writes_the_new_record() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("layout.json");
        let legacy = tmp.path().join("legacy.json");
        std::fs::write(
            &legacy,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":600,"focus":"read","book":null}}"#,
        )
        .unwrap();
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.use_project_records(tmp.path(), &path, &legacy);
        assert_eq!(state.saved.as_ref().unwrap().pair_ratio(), Some(600));
        assert!(!path.exists());
        let blocked = tmp.path().join("blocked");
        std::fs::write(&blocked, "").unwrap();
        assert!(state.confirm_record(&blocked.join("layout.json")).is_err());
        state.confirm_record(&path).unwrap();
        assert_eq!(load_record(&path, DEFAULT_SETUP), state.saved);
        assert!(legacy.exists());
    }

    #[test]
    fn desk_review_connected_setup_takes_precedence_over_the_last_saved_setup() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("layout.json");
        let internal = "eDP-1:1280x800";
        let external = "HDMI-A-1:1920x1080";
        let writing = Layout::pair(DeskView::Write, DeskView::Outline);
        let reading = Layout::pair(DeskView::Read, DeskView::Study);
        save_record(&path, internal, Some(&writing)).unwrap();
        save_record(&path, external, Some(&reading)).unwrap();
        let mut state = State {
            available: true,
            setup_key: internal.into(),
            ..State::default()
        };
        state.use_project_records(tmp.path(), &path, &tmp.path().join("legacy.json"));
        assert_eq!(state.saved, Some(writing.clone()));
        state.confirm_record(&path).unwrap();
        assert_eq!(load_record(&path, internal), Some(writing));
        assert_eq!(load_record(&path, external), Some(reading));
    }

    #[test]
    fn desk_review_open_beside_keeps_the_visible_solo_view() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        state.command(Command::OpenBeside(DeskView::Read), DeskView::Write);
        state.switch(DeskView::Write, DeskView::Study);
        assert_eq!(state.mode, Mode::Solo);
        state.command(Command::OpenBeside(DeskView::Outline), DeskView::Study);
        let layout = state.saved.unwrap();
        assert_eq!(layout.views(), [DeskView::Study, DeskView::Outline]);
        assert_eq!(layout.focus, DeskView::Study);
    }

    #[test]
    fn enforces_four_view_limit_one_nesting_level_and_no_duplicates() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        // 1 -> 2 views: Write | read
        assert_eq!(
            state.command(Command::OpenBeside(DeskView::Read), DeskView::Write),
            None
        );
        assert_eq!(
            state.saved.as_ref().unwrap().views(),
            vec![DeskView::Write, DeskView::Read]
        );
        // Duplicate view focuses it instead of duplicating.
        assert_eq!(
            state.command(Command::OpenBeside(DeskView::Read), DeskView::Write),
            None
        );
        assert_eq!(state.saved.as_ref().unwrap().leaf_count(), 2);
        assert_eq!(state.saved.as_ref().unwrap().focus, DeskView::Read);

        // 2 -> 3 views (nested): Write | (read / Outline)
        assert_eq!(
            state.command(Command::OpenBelow(DeskView::Outline), DeskView::Read),
            None
        );
        let layout = state.saved.as_ref().unwrap();
        assert_eq!(
            layout.views(),
            vec![DeskView::Write, DeskView::Read, DeskView::Outline]
        );
        assert!(layout.valid());

        // Attempting a second level of nesting inside the nested Vertical container is refused!
        assert_eq!(
            state.command(Command::OpenBeside(DeskView::Study), DeskView::Read),
            Some(LIMIT_NESTING)
        );
        assert_eq!(state.saved.as_ref().unwrap().leaf_count(), 3);

        // Adding Study below inside the same Vertical container (depth stays 2) succeeds -> 4 views.
        assert_eq!(
            state.command(Command::OpenBelow(DeskView::Study), DeskView::Outline),
            None
        );
        assert_eq!(state.saved.as_ref().unwrap().leaf_count(), 4);
        assert!(state.saved.as_ref().unwrap().valid());

        // Validation rejects a 5-leaf tree or a 3-deep nested tree or a duplicate leaf.
        let five_leaves = Layout {
            root: Node::Container {
                orientation: Orientation::Horizontal,
                display: DisplayMode::Split,
                shares: vec![200, 200, 200, 200, 200],
                children: vec![
                    Node::leaf(DeskView::Write),
                    Node::leaf(DeskView::Read),
                    Node::leaf(DeskView::Outline),
                    Node::leaf(DeskView::Study),
                    Node::leaf(DeskView::Write),
                ],
            },
            focus: DeskView::Write,
            book: None,
            screens: Default::default(),
        };
        assert!(!five_leaves.valid());

        let too_deep = Layout {
            root: Node::container(
                Orientation::Horizontal,
                vec![
                    Node::leaf(DeskView::Write),
                    Node::container(
                        Orientation::Vertical,
                        vec![
                            Node::leaf(DeskView::Read),
                            Node::container(
                                Orientation::Horizontal,
                                vec![Node::leaf(DeskView::Outline), Node::leaf(DeskView::Study)],
                            ),
                        ],
                    ),
                ],
            ),
            focus: DeskView::Write,
            book: None,
            screens: Default::default(),
        };
        assert!(!too_deep.valid());

        let duplicate = Layout {
            root: Node::container(
                Orientation::Horizontal,
                vec![Node::leaf(DeskView::Write), Node::leaf(DeskView::Write)],
            ),
            focus: DeskView::Write,
            book: None,
            screens: Default::default(),
        };
        assert!(!duplicate.valid());
    }

    #[test]
    fn directional_focus_and_swap_work_across_nested_three_and_four_view_trees() {
        let mut state = State {
            available: true,
            ..State::default()
        };
        // Build Write | (read / Outline)
        state.command(Command::OpenBeside(DeskView::Read), DeskView::Write);
        state.command(Command::Other, DeskView::Write);
        assert_eq!(state.saved.as_ref().unwrap().focus, DeskView::Read);
        state.command(Command::OpenBelow(DeskView::Outline), DeskView::Read);
        // Move focus back to Write
        state.command(Command::FocusDirection(Direction::Left), DeskView::Read);
        assert_eq!(state.saved.as_ref().unwrap().focus, DeskView::Write);

        // Right from Write -> read; Down from read -> Outline; Left from Outline -> Write; Up from Outline -> read.
        state.command(Command::FocusDirection(Direction::Right), DeskView::Write);
        assert_eq!(state.saved.as_ref().unwrap().focus, DeskView::Read);
        state.command(Command::FocusDirection(Direction::Down), DeskView::Read);
        assert_eq!(state.saved.as_ref().unwrap().focus, DeskView::Outline);
        state.command(Command::FocusDirection(Direction::Left), DeskView::Outline);
        assert_eq!(state.saved.as_ref().unwrap().focus, DeskView::Write);

        // Swap Write with right neighbor (read): Write moves to top-right, read moves to left, focus stays Write.
        state.command(Command::SwapDirection(Direction::Right), DeskView::Write);
        let layout = state.saved.as_ref().unwrap();
        assert_eq!(layout.focus, DeskView::Write);
        assert_eq!(
            layout.views(),
            vec![DeskView::Read, DeskView::Write, DeskView::Outline]
        );

        // Equalise sets [500, 500] on both root and nested container.
        state.command(Command::Move(Direction::Right), DeskView::Write);
        state.command(Command::Equalise, DeskView::Write);
        if let Node::Container {
            shares, children, ..
        } = &state.saved.as_ref().unwrap().root
        {
            assert_eq!(shares, &[500, 500]);
            if let Node::Container { shares: inner, .. } = &children[1] {
                assert_eq!(inner, &[500, 500]);
            } else {
                panic!("expected nested container");
            }
        } else {
            panic!("expected root container");
        }

        // Close Outline -> 2 views; close Write -> collapses back to solo.
        state.command(Command::FocusDirection(Direction::Down), DeskView::Write);
        assert_eq!(state.saved.as_ref().unwrap().focus, DeskView::Outline);
        state.command(Command::Close, DeskView::Outline);
        assert_eq!(
            state.saved.as_ref().unwrap().views(),
            vec![DeskView::Read, DeskView::Write]
        );
        state.command(Command::Close, DeskView::Write);
        assert_eq!(state.mode, Mode::Solo);
        assert_eq!(state.saved.as_ref().unwrap().views(), [DeskView::Read]);
        // Closing the last view refuses cleanly.
        assert_eq!(
            state.command(Command::Close, DeskView::Read),
            Some(CANNOT_CLOSE_LAST)
        );
    }

    #[test]
    fn keybindings_match_design_table() {
        let ca = KeyModifiers::CONTROL | KeyModifiers::ALT;
        let cas = ca | KeyModifiers::SHIFT;
        assert_eq!(
            Command::from_key(key(KeyCode::Left, ca)),
            Some(Command::FocusDirection(Direction::Left))
        );
        assert_eq!(
            Command::from_key(key(KeyCode::Down, ca)),
            Some(Command::FocusDirection(Direction::Down))
        );
        assert_eq!(
            Command::from_key(key(KeyCode::Right, cas)),
            Some(Command::Move(Direction::Right))
        );
        assert_eq!(
            Command::from_key(key(KeyCode::Up, cas)),
            Some(Command::Move(Direction::Up))
        );
        assert_eq!(
            Command::from_key(key(KeyCode::Char('s'), ca)),
            Some(Command::Swap)
        );
        assert_eq!(
            Command::from_key(key(KeyCode::Tab, ca)),
            Some(Command::Other)
        );
        assert_eq!(
            Command::from_key(key(KeyCode::Char('e'), ca)),
            Some(Command::Equalise)
        );
    }

    #[test]
    fn before_the_screens_are_known_the_last_saved_setup_is_restored() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("desk.json");
        let layout = Layout {
            root: Node::Container {
                orientation: Orientation::Vertical,
                display: DisplayMode::Split,
                shares: vec![600, 400],
                children: vec![Node::leaf(DeskView::Write), Node::leaf(DeskView::Outline)],
            },
            focus: DeskView::Outline,
            book: None,
            screens: Default::default(),
        };
        save_record(&path, "Virtual-1:1280x800", Some(&layout)).unwrap();
        // At sign-in the screens aren't known yet, so the key is the default.
        assert_eq!(load_record(&path, DEFAULT_SETUP), Some(layout.clone()));
        assert_eq!(load_record(&path, "Virtual-1:1280x800"), Some(layout));
    }

    #[test]
    fn save_load_round_trip_rejects_bad_files_and_migrates_legacy_pair() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("layout.json");
        let setup = format_setup_key(&[("eDP-1".into(), 1366, 768)]);
        assert_eq!(setup, "eDP-1:1366x768");

        let mut layout = Layout {
            root: Node::container(
                Orientation::Horizontal,
                vec![
                    Node::leaf(DeskView::Write),
                    Node::container(
                        Orientation::Vertical,
                        vec![Node::leaf(DeskView::Read), Node::leaf(DeskView::Outline)],
                    ),
                ],
            ),
            focus: DeskView::Outline,
            book: Some("a".repeat(64)),
            screens: Default::default(),
        };
        layout.root.set_focused_preset(DeskView::Write, 600);
        save_record(&path, &setup, Some(&layout)).unwrap();
        assert_eq!(load_record(&path, &setup), Some(layout.clone()));

        // Bad files: wrong version, unknown display mode ("tabs"), oversized, symlink.
        let bad_version = tmp.path().join("bad-ver.json");
        std::fs::write(&bad_version, r#"{"version":2,"setups":{}}"#).unwrap();
        assert_eq!(load_record(&bad_version, &setup), None);

        let bad_display = tmp.path().join("bad-display.json");
        std::fs::write(
            &bad_display,
            r#"{"version":1,"setups":{"default":{"root":{"kind":"container","orientation":"horizontal","display":"tabs","shares":[500,500],"children":[{"kind":"leaf","view":"write"},{"kind":"leaf","view":"read"}]},"focus":"write"}}}"#,
        )
        .unwrap();
        assert_eq!(load_record(&bad_display, DEFAULT_SETUP), None);

        let huge = tmp.path().join("huge.json");
        std::fs::write(&huge, vec![b' '; MAX_RECORD_BYTES + 10]).unwrap();
        assert_eq!(load_record(&huge, &setup), None);

        #[cfg(unix)]
        {
            let link = tmp.path().join("link.json");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert_eq!(load_record(&link, &setup), None);
        }

        // Legacy desk-pairs record migrates into a 2-view Layout.
        let legacy = tmp.path().join("legacy-pair.json");
        std::fs::write(
            &legacy,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":600,"focus":"read","book":null}}"#,
        )
        .unwrap();
        let migrated = load_legacy_pair(&legacy).unwrap();
        assert_eq!(migrated.views(), vec![DeskView::Write, DeskView::Read]);
        assert_eq!(migrated.focus, DeskView::Read);
        assert_eq!(migrated.pair_ratio(), Some(600));
        assert_eq!(migrated.pair_orientation(), Some(Orientation::Horizontal));
    }

    #[test]
    fn replace_split_preset_focus_and_menu_choices_work() {
        // Console / non-sway leaves menu choices empty.
        let console = State::default();
        assert!(console.choices(DeskView::Write).is_empty());

        let mut state = State {
            available: true,
            ..State::default()
        };
        let solo_choices = state.choices(DeskView::Write);
        assert!(solo_choices.contains(&Command::OpenBeside(DeskView::Read)));
        assert!(solo_choices.contains(&Command::OpenBelow(DeskView::Outline)));
        assert!(!solo_choices.contains(&Command::Close));
        assert!(!solo_choices.contains(&Command::Equalise));

        // Legacy PairWith opens beside on solo, replaces companion on pair.
        assert_eq!(
            state.command(Command::PairWith(DeskView::Read), DeskView::Write),
            None
        );
        assert_eq!(
            state.saved.as_ref().unwrap().views(),
            vec![DeskView::Write, DeskView::Read]
        );
        assert_eq!(
            state.command(Command::PairWith(DeskView::Outline), DeskView::Write),
            None
        );
        assert_eq!(
            state.saved.as_ref().unwrap().views(),
            vec![DeskView::Write, DeskView::Outline]
        );

        // ReplaceWith replaces focused leaf in place.
        assert_eq!(
            state.command(Command::ReplaceWith(DeskView::Study), DeskView::Outline),
            None
        );
        assert_eq!(
            state.saved.as_ref().unwrap().views(),
            vec![DeskView::Write, DeskView::Study]
        );

        // Split & Preset adjust focused container.
        assert_eq!(
            state.command(Command::Split(Orientation::Vertical), DeskView::Write),
            None
        );
        assert_eq!(
            state.saved.as_ref().unwrap().pair_orientation(),
            Some(Orientation::Vertical)
        );
        assert_eq!(state.command(Command::Preset(700), DeskView::Write), None);
        assert_eq!(state.saved.as_ref().unwrap().pair_ratio(), Some(700));

        // Focus toggles Mode::Focus <-> Mode::Pair.
        assert_eq!(state.command(Command::Focus, DeskView::Write), None);
        assert_eq!(state.mode, Mode::Focus);
        assert_eq!(state.command(Command::Focus, DeskView::Write), None);
        assert_eq!(state.mode, Mode::Pair);

        // Multi-view menu includes Close and Equalise.
        let multi_choices = state.choices(DeskView::Write);
        assert!(multi_choices.contains(&Command::Close));
        assert!(multi_choices.contains(&Command::Equalise));
    }

    #[cfg(unix)]
    #[test]
    fn desk_round5_record_readers_use_nofollow_and_reject_non_regular() {
        use std::ffi::CString;
        use std::os::fd::AsRawFd;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target.json");
        std::fs::write(&target, r#"{"version":1,"setups":{}}"#).unwrap();
        let legacy = dir.path().join("legacy.json");
        std::fs::write(
            &legacy,
            r#"{"version":1,"pair":{"views":["write","read"],"orientation":"horizontal","ratio":500,"focus":"write"}}"#,
        )
        .unwrap();
        assert!(load_legacy_pair(&legacy).is_some());

        let link = dir.path().join("link.json");
        symlink(&target, &link).unwrap();
        let legacy_link = dir.path().join("legacy-link.json");
        symlink(&legacy, &legacy_link).unwrap();
        assert_eq!(
            (
                read_record(&link).is_err(),
                load_legacy_pair(&legacy_link).is_none(),
            ),
            (true, true)
        );

        let subdir = dir.path().join("subdir.json");
        std::fs::create_dir(&subdir).unwrap();
        assert!(open_regular_no_follow(&subdir).is_err());
        assert!(read_record(&subdir).is_err());
        assert!(load_legacy_pair(&subdir).is_none());

        let fifo = dir.path().join("fifo.json");
        let c_fifo = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);
        let file = open_regular_no_follow(&target).unwrap().unwrap();
        let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        assert!(flags >= 0 && flags & libc::O_NONBLOCK != 0);
        assert!(open_regular_no_follow(&fifo).is_err());
        assert!(read_record(&fifo).is_err());
        assert!(load_legacy_pair(&fifo).is_none());

        assert!(read_record(&target).unwrap().is_some());
    }
}
