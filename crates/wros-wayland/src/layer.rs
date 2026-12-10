//! `wlr-layer-shell` surface roles: geometry, protocol support and output bookkeeping.
//!
//! Everything here is plain data with no Wayland objects, so it is testable without a
//! compositor. The Wayland side lives in `client.rs`.

use crate::{PixelSize, WindowId};
use std::{collections::BTreeMap, io};

/// Newest `zwlr_layer_shell_v1` version WrOS binds. Version 4 adds `on_demand` keyboard
/// interactivity, which overlays need; version 5 only adds `set_layer`.
pub const MAX_LAYER_SHELL_VERSION: u32 = 4;

/// First `zwlr_layer_shell_v1` version with `on_demand` keyboard interactivity.
pub const ON_DEMAND_MIN_VERSION: u32 = 4;

/// Placeholder width of a bar before the compositor's first configure supplies the real one.
pub const BAR_PLACEHOLDER_WIDTH: u32 = 640;

/// Layer-shell namespace of the top bar surface.
pub const NAMESPACE_BAR_TOP: &str = "wros.bar.top";
/// Layer-shell namespace of the bottom bar surface.
pub const NAMESPACE_BAR_BOTTOM: &str = "wros.bar.bottom";
/// Layer-shell namespace of overlay (menu and status panel) surfaces.
pub const NAMESPACE_OVERLAY: &str = "wros.overlay";

/// Whether the compositor offers `zwlr_layer_shell_v1`. Absence is a normal value so the
/// caller can fall back to per-view bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerShellSupport {
    Absent,
    Available { version: u32 },
}

impl LayerShellSupport {
    /// Build from the version the registry advertised, if it advertised the global at all.
    pub fn from_offered(offered: Option<u32>) -> Self {
        match offered {
            Some(version) if version > 0 => Self::Available {
                version: version.min(MAX_LAYER_SHELL_VERSION),
            },
            _ => Self::Absent,
        }
    }

    pub fn is_available(self) -> bool {
        matches!(self, Self::Available { .. })
    }

    /// Whether overlays can ask for `on_demand` keyboard interactivity.
    pub fn supports_on_demand(self) -> bool {
        matches!(self, Self::Available { version } if version >= ON_DEMAND_MIN_VERSION)
    }
}

/// Stable identifier of a `wl_output`, taken from its registry global name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct OutputId(pub(crate) u32);

impl OutputId {
    pub fn raw(self) -> u32 {
        self.0
    }
}

/// An announced output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputInfo {
    pub id: OutputId,
    /// Connector name such as `eDP-1` (`wl_output` version 4 and later).
    pub name: Option<String>,
    pub scale: i32,
}

/// A change in the set of announced outputs, returned by `take_output_changes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputChange {
    Added(OutputId),
    Removed(OutputId),
}

#[derive(Debug, Clone)]
struct OutputEntry {
    id: OutputId,
    name: Option<String>,
    scale: i32,
    announced: bool,
}

/// Which outputs exist, with their names and scales. An output counts as announced once
/// its first `wl_output.done` arrives, so its name is known by then.
#[derive(Debug, Default)]
pub struct OutputTable {
    entries: Vec<OutputEntry>,
    changes: Vec<OutputChange>,
}

impl OutputTable {
    pub fn add(&mut self, id: OutputId) {
        if self.entries.iter().all(|entry| entry.id != id) {
            self.entries.push(OutputEntry {
                id,
                name: None,
                scale: 1,
                announced: false,
            });
        }
    }

    pub fn set_name(&mut self, id: OutputId, name: String) {
        if let Some(entry) = self.entry_mut(id) {
            entry.name = Some(name);
        }
    }

    pub fn set_scale(&mut self, id: OutputId, scale: i32) {
        if let Some(entry) = self.entry_mut(id) {
            entry.scale = scale.max(1);
        }
    }

    /// `wl_output.done`: the output is complete; announce it the first time.
    pub fn mark_done(&mut self, id: OutputId) {
        if let Some(entry) = self.entry_mut(id)
            && !entry.announced
        {
            entry.announced = true;
            self.changes.push(OutputChange::Added(id));
        }
    }

    /// Forget an output. Returns whether it was known. Only an announced output reports
    /// a `Removed` change, since the caller never heard of the others.
    pub fn remove(&mut self, id: OutputId) -> bool {
        let Some(index) = self.entries.iter().position(|entry| entry.id == id) else {
            return false;
        };
        let entry = self.entries.remove(index);
        if entry.announced {
            self.changes.push(OutputChange::Removed(id));
        }
        true
    }

    pub fn contains(&self, id: OutputId) -> bool {
        self.entries.iter().any(|entry| entry.id == id)
    }

    /// Announced outputs, in the order the compositor advertised them.
    pub fn announced(&self) -> Vec<OutputInfo> {
        self.entries
            .iter()
            .filter(|entry| entry.announced)
            .map(|entry| OutputInfo {
                id: entry.id,
                name: entry.name.clone(),
                scale: entry.scale,
            })
            .collect()
    }

    pub fn take_changes(&mut self) -> Vec<OutputChange> {
        std::mem::take(&mut self.changes)
    }

    fn entry_mut(&mut self, id: OutputId) -> Option<&mut OutputEntry> {
        self.entries.iter_mut().find(|entry| entry.id == id)
    }
}

/// Edge of the output a bar sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarEdge {
    Top,
    Bottom,
}

/// A rectangle in output-local pixels, measured from the output's top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// The layer-shell layer a surface lives on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerLevel {
    Top,
    Overlay,
}

/// Keyboard interactivity of a layer surface. WrOS never uses `exclusive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKeyboard {
    None,
    OnDemand,
}

/// Which output edges a surface is anchored to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LayerAnchors {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl LayerAnchors {
    /// Protocol bitfield: top 1, bottom 2, left 4, right 8.
    pub fn bits(self) -> u32 {
        u32::from(self.top)
            | u32::from(self.bottom) << 1
            | u32::from(self.left) << 2
            | u32::from(self.right) << 3
    }
}

/// Margins from the anchored edges, in pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LayerMargin {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

/// Everything `zwlr_layer_surface_v1` needs to be configured for one WrOS surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerSpec {
    pub namespace: &'static str,
    pub level: LayerLevel,
    pub anchors: LayerAnchors,
    /// Requested size; a zero component lets the compositor choose it from the anchors.
    pub size: (u32, u32),
    /// Pixels reserved at the anchored edge; `-1` ignores other surfaces' zones.
    pub exclusive_zone: i32,
    pub margin: LayerMargin,
    pub keyboard: LayerKeyboard,
}

impl LayerSpec {
    /// A bar spanning the full width of an output on `edge`, `height` pixels tall, on the
    /// top layer. Its exclusive zone equals its height so tiled windows sit between the bars.
    pub fn bar(edge: BarEdge, height: u32) -> io::Result<Self> {
        let zone = i32::try_from(height)
            .ok()
            .filter(|zone| *zone > 0)
            .ok_or_else(|| invalid("bar height must be between 1 and i32::MAX pixels"))?;
        let (namespace, anchors) = match edge {
            BarEdge::Top => (
                NAMESPACE_BAR_TOP,
                LayerAnchors {
                    top: true,
                    left: true,
                    right: true,
                    ..LayerAnchors::default()
                },
            ),
            BarEdge::Bottom => (
                NAMESPACE_BAR_BOTTOM,
                LayerAnchors {
                    bottom: true,
                    left: true,
                    right: true,
                    ..LayerAnchors::default()
                },
            ),
        };
        Ok(Self {
            namespace,
            level: LayerLevel::Top,
            anchors,
            size: (0, height),
            exclusive_zone: zone,
            margin: LayerMargin::default(),
            keyboard: LayerKeyboard::None,
        })
    }

    /// An overlay-layer surface at `rect`, measured from the output's top-left corner.
    /// It takes keyboard input on demand and reserves no space (zone `-1` places it
    /// against the real output edges, not inside the bars' zones).
    pub fn overlay(rect: PixelRect) -> io::Result<Self> {
        if rect.width == 0 || rect.height == 0 {
            return Err(invalid("overlay must be at least 1x1 pixels"));
        }
        if i32::try_from(rect.width).is_err() || i32::try_from(rect.height).is_err() {
            return Err(invalid("overlay size overflows i32"));
        }
        Ok(Self {
            namespace: NAMESPACE_OVERLAY,
            level: LayerLevel::Overlay,
            anchors: LayerAnchors {
                top: true,
                left: true,
                ..LayerAnchors::default()
            },
            size: (rect.width, rect.height),
            exclusive_zone: -1,
            margin: LayerMargin {
                top: rect.y,
                left: rect.x,
                ..LayerMargin::default()
            },
            keyboard: LayerKeyboard::OnDemand,
        })
    }

    /// Buffer size to use until the compositor's first configure.
    pub fn initial_pixels(&self) -> PixelSize {
        PixelSize {
            width: if self.size.0 == 0 {
                BAR_PLACEHOLDER_WIDTH
            } else {
                self.size.0
            },
            height: self.size.1.max(1),
        }
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Resolve a `zwlr_layer_surface_v1.configure` into a size: a zero component means the
/// compositor left it to the client, so the current size is kept.
pub fn resolve_configure(current: PixelSize, width: u32, height: u32) -> PixelSize {
    PixelSize {
        width: if width == 0 { current.width } else { width },
        height: if height == 0 { current.height } else { height },
    }
}

/// Which output each layer surface was created on.
#[derive(Debug, Default)]
pub struct LayerBook {
    surfaces: BTreeMap<u64, OutputId>,
}

impl LayerBook {
    pub fn add(&mut self, window: WindowId, output: OutputId) {
        self.surfaces.insert(window.0, output);
    }

    /// Forget one surface. Returns whether it was a layer surface.
    pub fn remove(&mut self, window: WindowId) -> bool {
        self.surfaces.remove(&window.0).is_some()
    }

    pub fn contains(&self, window: WindowId) -> bool {
        self.surfaces.contains_key(&window.0)
    }

    pub fn output_of(&self, window: WindowId) -> Option<OutputId> {
        self.surfaces.get(&window.0).copied()
    }

    pub fn on_output(&self, output: OutputId) -> Vec<WindowId> {
        self.surfaces
            .iter()
            .filter(|(_, owner)| **owner == output)
            .map(|(id, _)| WindowId(*id))
            .collect()
    }

    /// Forget every surface on `output` and return them so the caller can tear them down.
    pub fn remove_output(&mut self, output: OutputId) -> Vec<WindowId> {
        let doomed = self.on_output(output);
        self.surfaces.retain(|_, owner| *owner != output);
        doomed
    }

    pub fn len(&self) -> usize {
        self.surfaces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.surfaces.is_empty()
    }
}
