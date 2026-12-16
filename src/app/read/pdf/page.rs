//! Original page view for PDFs on the graphical desk: viewport math, clipped tile cache,
//! overlays, zoom/pan, and pointer hit testing.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};
use wros_graphics::unifont::{CELL_HEIGHT, CELL_WIDTH};

const fn cell_w() -> i32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    {
        CELL_WIDTH as i32
    }
}

const fn cell_h() -> i32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
    {
        CELL_HEIGHT as i32
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn f32_to_u32_clamped(v: f32, max: u32) -> u32 {
    if !v.is_finite() || v <= 0.0 {
        0
    } else {
        (v.round() as u32).min(max)
    }
}

#[allow(clippy::cast_possible_truncation)]
fn f32_to_i32(v: f32) -> i32 {
    v as i32
}

use wros_wayland::image::{Bitmap, Placement};

use crate::pdf_reader::{Error, Glyph, PageFacts, Rect as PdfRect, Tile};

const ZOOM_LEVELS: [f32; 9] = [1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 6.0, 8.0];
const MAX_TILE_EDGE: u32 = 512;
const MAX_ZOOM_EDGE: u32 = 16_384;
const MIN_PAN_STEP: i32 = 32;
const SCROLL_PAN_STEP: i32 = 48;

const SELECTION_RGBA: [u8; 4] = [66, 133, 244, 96];
const SEARCH_HIT_RGBA: [u8; 4] = [245, 180, 0, 108];
const SAVED_MARK_RGBA: [u8; 4] = [235, 195, 60, 88];
const CARET_RGBA: [u8; 4] = [24, 90, 210, 220];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ViewMode {
    Original,
    Fitted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Selection {
    pub anchor: u32,
    pub focus: u32,
}

impl Selection {
    pub(super) fn range(self) -> (u32, u32) {
        (self.anchor.min(self.focus), self.anchor.max(self.focus))
    }
}

#[allow(dead_code)] // SearchHit and SavedMark are wired for sessions 3 and 5.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OverlayKind {
    Selection,
    SearchHit,
    SavedMark,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct PageOverlay {
    pub rect: PdfRect,
    pub kind: OverlayKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TileKey {
    pub page: u32,
    pub tile: Tile,
}

pub(super) struct TileRequest {
    pub page: u32,
    pub tile: Tile,
    pub generation: u64,
    pub cancel: Arc<AtomicBool>,
}

struct TileEntry {
    key: TileKey,
    bitmap: Arc<Bitmap>,
}

struct PendingTile {
    generation: u64,
    key: TileKey,
    bitmap: Bitmap,
    cancel: Arc<AtomicBool>,
}

/// Geometry of the rendered PDF page inside the terminal cell viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Viewport {
    pub area: Rect,
    pub vp_x: i32,
    pub vp_y: i32,
    pub vp_w: i32,
    pub vp_h: i32,
    pub page_width: u32,
    pub page_height: u32,
    pub pan_x: i32,
    pub pan_y: i32,
    pub max_pan_x: i32,
    pub max_pan_y: i32,
    pub origin_x: i32,
    pub origin_y: i32,
}

impl Viewport {
    pub(super) fn compute(
        facts: &PageFacts,
        area: Rect,
        zoom: f32,
        pan: (i32, i32),
    ) -> Option<Self> {
        if area.is_empty() || facts.width <= 0.0 || facts.height <= 0.0 {
            return None;
        }
        let vp_x = i32::from(area.x) * cell_w();
        let vp_y = i32::from(area.y) * cell_h();
        let vp_w = i32::from(area.width) * cell_w();
        let vp_h = i32::from(area.height) * cell_h();
        if vp_w <= 0 || vp_h <= 0 {
            return None;
        }
        let fit_scale = (vp_w as f32 / facts.width).min(vp_h as f32 / facts.height);
        let scale = fit_scale * zoom;
        let page_width = f32_to_u32_clamped(facts.width * scale, MAX_ZOOM_EDGE).max(1);
        let page_height = f32_to_u32_clamped(facts.height * scale, MAX_ZOOM_EDGE).max(1);
        let max_pan_x = (page_width.cast_signed() - vp_w).max(0);
        let max_pan_y = (page_height.cast_signed() - vp_h).max(0);
        let pan_x = pan.0.clamp(0, max_pan_x);
        let pan_y = pan.1.clamp(0, max_pan_y);
        let origin_x = if page_width.cast_signed() <= vp_w {
            vp_x + (vp_w - page_width.cast_signed()) / 2
        } else {
            vp_x - pan_x
        };
        let origin_y = if page_height.cast_signed() <= vp_h {
            vp_y + (vp_h - page_height.cast_signed()) / 2
        } else {
            vp_y - pan_y
        };
        Some(Self {
            area,
            vp_x,
            vp_y,
            vp_w,
            vp_h,
            page_width,
            page_height,
            pan_x,
            pan_y,
            max_pan_x,
            max_pan_y,
            origin_x,
            origin_y,
        })
    }

    pub(super) fn contains_surface_pixel(&self, x: i32, y: i32) -> bool {
        x >= self.vp_x && x < self.vp_x + self.vp_w && y >= self.vp_y && y < self.vp_y + self.vp_h
    }

    pub(super) fn visible_tiles(&self) -> Vec<Tile> {
        let vis_x0 = (self.vp_x - self.origin_x)
            .clamp(0, self.page_width.cast_signed())
            .cast_unsigned();
        let vis_y0 = (self.vp_y - self.origin_y)
            .clamp(0, self.page_height.cast_signed())
            .cast_unsigned();
        let vis_x1 = (self.vp_x + self.vp_w - self.origin_x)
            .clamp(0, self.page_width.cast_signed())
            .cast_unsigned();
        let vis_y1 = (self.vp_y + self.vp_h - self.origin_y)
            .clamp(0, self.page_height.cast_signed())
            .cast_unsigned();
        if vis_x0 >= vis_x1 || vis_y0 >= vis_y1 {
            return Vec::new();
        }
        let col_start = vis_x0 / MAX_TILE_EDGE;
        let col_end = (vis_x1 - 1) / MAX_TILE_EDGE;
        let row_start = vis_y0 / MAX_TILE_EDGE;
        let row_end = (vis_y1 - 1) / MAX_TILE_EDGE;
        let mut tiles = Vec::new();
        for row in row_start..=row_end {
            for col in col_start..=col_end {
                let x = (col * MAX_TILE_EDGE).max(vis_x0);
                let y = (row * MAX_TILE_EDGE).max(vis_y0);
                let x1 = ((col + 1) * MAX_TILE_EDGE).min(vis_x1);
                let y1 = ((row + 1) * MAX_TILE_EDGE).min(vis_y1);
                let width = x1.saturating_sub(x);
                let height = y1.saturating_sub(y);
                if width > 0 && height > 0 {
                    tiles.push(Tile {
                        page_width: self.page_width,
                        page_height: self.page_height,
                        x,
                        y,
                        width,
                        height,
                    });
                }
            }
        }
        tiles
    }

    /// Map an unrotated PDF user-space point into rotated, cropped page pixels (top-left origin).
    pub(super) fn pdf_point_to_page_pixel(
        &self,
        facts: &PageFacts,
        pdf_x: f32,
        pdf_y: f32,
    ) -> Option<(f32, f32)> {
        let crop_w = facts.crop.right - facts.crop.left;
        let crop_h = facts.crop.top - facts.crop.bottom;
        if crop_w <= 0.0 || crop_h <= 0.0 {
            return None;
        }
        let u = (pdf_x - facts.crop.left) / crop_w;
        let v = (pdf_y - facts.crop.bottom) / crop_h;
        let (dx, dy) = match facts.rotation % 4 {
            0 => (u, 1.0 - v),
            1 => (v, u),
            2 => (1.0 - u, v),
            _ => (1.0 - v, 1.0 - u),
        };
        Some((dx * self.page_width as f32, dy * self.page_height as f32))
    }

    /// Map a surface pixel coordinate back into unrotated PDF user-space coordinates.
    pub(super) fn surface_pixel_to_pdf_point(
        &self,
        facts: &PageFacts,
        surf_x: i32,
        surf_y: i32,
    ) -> Option<(f32, f32)> {
        if !self.contains_surface_pixel(surf_x, surf_y) {
            return None;
        }
        let crop_w = facts.crop.right - facts.crop.left;
        let crop_h = facts.crop.top - facts.crop.bottom;
        if crop_w <= 0.0 || crop_h <= 0.0 {
            return None;
        }
        let page_x = (surf_x - self.origin_x) as f32;
        let page_y = (surf_y - self.origin_y) as f32;
        if page_x < 0.0
            || page_y < 0.0
            || page_x > self.page_width as f32
            || page_y > self.page_height as f32
        {
            return None;
        }
        let dx = page_x / self.page_width as f32;
        let dy = page_y / self.page_height as f32;
        let (u, v) = match facts.rotation % 4 {
            0 => (dx, 1.0 - dy),
            1 => (dy, dx),
            2 => (1.0 - dx, dy),
            _ => (1.0 - dy, 1.0 - dx),
        };
        Some((facts.crop.left + u * crop_w, facts.crop.bottom + v * crop_h))
    }

    /// Map an unrotated PDF rectangle to surface pixel coordinates `(x, y, width, height)`.
    pub(super) fn pdf_rect_to_surface_box(
        &self,
        facts: &PageFacts,
        rect: PdfRect,
    ) -> Option<(i32, i32, u32, u32)> {
        let (x0, y0) = self.pdf_point_to_page_pixel(facts, rect.left, rect.bottom)?;
        let (x1, y1) = self.pdf_point_to_page_pixel(facts, rect.right, rect.top)?;
        let left = f32_to_i32(x0.min(x1).floor());
        let right = f32_to_i32(x0.max(x1).ceil());
        let top = f32_to_i32(y0.min(y1).floor());
        let bottom = f32_to_i32(y0.max(y1).ceil());
        let width = (right - left).max(1).cast_unsigned();
        let height = (bottom - top).max(1).cast_unsigned();
        Some((self.origin_x + left, self.origin_y + top, width, height))
    }
}

/// Find the source glyph offset at an unrotated PDF point.
/// Prefers exact containment (smallest area on overlap), then falls back to the nearest bounded glyph.
pub(super) fn hit_test_glyph(glyphs: &[Glyph], pdf_x: f32, pdf_y: f32) -> Option<u32> {
    let mut best_inside: Option<(u32, f32)> = None;
    let mut best_near: Option<(u32, f32)> = None;
    for glyph in glyphs {
        let Some(rect) = glyph.bounds else {
            continue;
        };
        if pdf_x >= rect.left && pdf_x <= rect.right && pdf_y >= rect.bottom && pdf_y <= rect.top {
            let area = (rect.right - rect.left) * (rect.top - rect.bottom);
            if best_inside.is_none_or(|(_, best)| area < best) {
                best_inside = Some((glyph.offset, area));
            }
        } else if best_inside.is_none() {
            let cx = pdf_x.clamp(rect.left, rect.right);
            let cy = pdf_y.clamp(rect.bottom, rect.top);
            let dx = pdf_x - cx;
            let dy = pdf_y - cy;
            let dist_sq = dx * dx + dy * dy;
            if best_near.is_none_or(|(_, best)| dist_sq < best) {
                best_near = Some((glyph.offset, dist_sq));
            }
        }
    }
    best_inside.or(best_near).map(|(offset, _)| offset)
}

/// Extract text for a source glyph offset range `[start, end]`, matching fitted-text hyphen rules.
#[cfg(test)]
pub(super) fn selected_text(glyphs: &[Glyph], start: u32, end: u32) -> String {
    let mut text = String::new();
    let mut hyphen = false;
    let mut carriage = false;
    for glyph in glyphs {
        if glyph.offset < start || glyph.offset > end {
            continue;
        }
        match glyph.value {
            '\u{2}' => {
                text.push('-');
                hyphen = true;
            }
            '\r' | '\n' if glyph.generated => {
                if !hyphen && !(glyph.value == '\n' && carriage) {
                    text.push('\n');
                }
            }
            value if glyph.bounds.is_some() || glyph.generated => {
                text.push(value);
                hyphen = false;
            }
            _ => {}
        }
        carriage = glyph.value == '\r';
    }
    text
}

/// Merge adjacent glyph highlight boxes on the same visual line into clean translucent placements.
pub(super) fn selection_overlays(
    glyphs: &[Glyph],
    facts: &PageFacts,
    span: (u32, u32),
    viewport: &Viewport,
    clip: Rect,
    rgba: [u8; 4],
) -> Vec<Placement> {
    let mut boxes: Vec<(i32, i32, i32, i32)> = Vec::new();
    for glyph in glyphs {
        if glyph.offset < span.0 || glyph.offset > span.1 {
            continue;
        }
        let Some(rect) = glyph.bounds else {
            continue;
        };
        let Some((x, y, w, h)) = viewport.pdf_rect_to_surface_box(facts, rect) else {
            continue;
        };
        let right = x + w.cast_signed();
        let bottom = y + h.cast_signed();
        if let Some(last) = boxes.last_mut() {
            let overlap_y = last.3.min(bottom) - last.1.max(top_of(y));
            let min_h = (last.3 - last.1).min(bottom - y).max(1);
            let gap_x = (x - last.2).max(last.0 - right);
            if overlap_y * 2 >= min_h && gap_x <= 8 {
                last.0 = last.0.min(x);
                last.1 = last.1.min(y);
                last.2 = last.2.max(right);
                last.3 = last.3.max(bottom);
                continue;
            }
        }
        boxes.push((x, y, right, bottom));
    }
    boxes
        .into_iter()
        .filter_map(|(x0, y0, x1, y1)| {
            let w = u32::try_from(x1 - x0).ok().filter(|w| *w > 0)?;
            let h = u32::try_from(y1 - y0).ok().filter(|h| *h > 0)?;
            Some(Placement::tint(x0, y0, w, h, rgba, clip))
        })
        .collect()
}

fn tiles_intersect(a: Tile, b: Tile) -> bool {
    a.x < b.x.saturating_add(b.width)
        && a.x.saturating_add(a.width) > b.x
        && a.y < b.y.saturating_add(b.height)
        && a.y.saturating_add(a.height) > b.y
}

fn top_of(y: i32) -> i32 {
    y
}

#[derive(Default)]
pub(super) struct PageView {
    cache: VecDeque<TileEntry>,
    pending: Option<PendingTile>,
    generation: u64,
    viewport_area: Option<Rect>,
    last_viewport: Option<Viewport>,
    zoom_index: usize,
    pan: (i32, i32),
    pointer_pixel: Option<(i32, i32)>,
    dragging: bool,
    pub(super) budget_full: bool,
    pub(super) render_error: Option<String>,
}

impl PageView {
    pub(super) fn zoom(&self) -> f32 {
        ZOOM_LEVELS[self.zoom_index]
    }

    pub(super) fn zoom_label(&self) -> String {
        if self.zoom_index == 0 {
            "Fit".into()
        } else {
            format!("{}%", f32_to_u32_clamped(self.zoom() * 100.0, 10_000))
        }
    }

    pub(super) fn tile_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn can_pan_horizontal(&self) -> bool {
        self.last_viewport.is_some_and(|vp| vp.max_pan_x > 0)
    }

    pub(super) fn can_pan_vertical(&self) -> bool {
        self.last_viewport.is_some_and(|vp| vp.max_pan_y > 0)
    }

    pub(super) fn pan_step(&self) -> (i32, i32) {
        let Some(vp) = self.last_viewport else {
            return (MIN_PAN_STEP, MIN_PAN_STEP);
        };
        (
            (vp.vp_w / 8).max(MIN_PAN_STEP),
            (vp.vp_h / 8).max(MIN_PAN_STEP),
        )
    }

    pub(super) fn page_pan_step(&self) -> i32 {
        self.last_viewport.map_or(MIN_PAN_STEP * 4, |vp| {
            ((vp.vp_h * 85) / 100).max(MIN_PAN_STEP)
        })
    }

    pub(super) fn zoom_in(&mut self, facts: &PageFacts) -> bool {
        if self.zoom_index + 1 >= ZOOM_LEVELS.len() {
            return false;
        }
        self.set_zoom_index(self.zoom_index + 1, facts);
        true
    }

    pub(super) fn zoom_out(&mut self, facts: &PageFacts) -> bool {
        if self.zoom_index == 0 {
            return false;
        }
        self.set_zoom_index(self.zoom_index - 1, facts);
        true
    }

    pub(super) fn zoom_reset(&mut self) {
        if self.zoom_index != 0 || self.pan != (0, 0) {
            self.zoom_index = 0;
            self.pan = (0, 0);
            self.cancel_pending();
            self.cache.clear();
            self.budget_full = false;
            self.render_error = None;
        }
    }

    fn set_zoom_index(&mut self, next: usize, facts: &PageFacts) {
        let anchor = self.last_viewport.map(|vp| {
            let cx = (vp.vp_x + vp.vp_w / 2 - vp.origin_x) as f32 / vp.page_width as f32;
            let cy = (vp.vp_y + vp.vp_h / 2 - vp.origin_y) as f32 / vp.page_height as f32;
            (cx.clamp(0.0, 1.0), cy.clamp(0.0, 1.0), vp.area)
        });
        self.zoom_index = next;
        if let Some((cx, cy, area)) = anchor
            && let Some(new_vp) = Viewport::compute(facts, area, self.zoom(), (0, 0))
        {
            let pan_x = f32_to_i32((cx * new_vp.page_width as f32).round()) - new_vp.vp_w / 2;
            let pan_y = f32_to_i32((cy * new_vp.page_height as f32).round()) - new_vp.vp_h / 2;
            self.pan = (
                pan_x.clamp(0, new_vp.max_pan_x),
                pan_y.clamp(0, new_vp.max_pan_y),
            );
        } else {
            self.pan = (0, 0);
        }
        self.cancel_pending();
        self.cache.clear();
        self.budget_full = false;
        self.render_error = None;
    }

    pub(super) fn pan_by(&mut self, dx: i32, dy: i32, facts: &PageFacts) -> bool {
        let Some(area) = self.viewport_area else {
            return false;
        };
        let Some(vp) = Viewport::compute(facts, area, self.zoom(), self.pan) else {
            return false;
        };
        let next = (
            self.pan.0.saturating_add(dx).clamp(0, vp.max_pan_x),
            self.pan.1.saturating_add(dy).clamp(0, vp.max_pan_y),
        );
        if next == self.pan {
            return false;
        }
        self.pan = next;
        true
    }

    pub(super) fn pan_to_edge(&mut self, bottom: bool, facts: &PageFacts) {
        if !bottom {
            self.pan = (0, 0);
        } else if let Some(area) = self.viewport_area
            && let Some(vp) = Viewport::compute(facts, area, self.zoom(), self.pan)
        {
            self.pan = (0, vp.max_pan_y);
        }
    }

    /// Pan Original view so `rect` (in PDF page coordinates) is visible inside `area`,
    /// clamping both axes to the page bounds.
    #[allow(clippy::cast_possible_truncation)] // finite page pixels; `as` saturates
    pub(super) fn pan_to_pdf_rect(&mut self, rect: PdfRect, facts: &PageFacts, area: Rect) -> bool {
        let Some(vp) = Viewport::compute(facts, area, self.zoom(), self.pan) else {
            return false;
        };
        let corners = [
            (rect.left, rect.bottom),
            (rect.left, rect.top),
            (rect.right, rect.bottom),
            (rect.right, rect.top),
        ];
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for (px, py) in corners {
            let Some((sx, sy)) = vp.pdf_point_to_page_pixel(facts, px, py) else {
                continue;
            };
            min_x = min_x.min(sx);
            min_y = min_y.min(sy);
            max_x = max_x.max(sx);
            max_y = max_y.max(sy);
        }
        if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
            return false;
        }
        let mut next_x = vp.pan_x;
        let mut next_y = vp.pan_y;
        let left = min_x.floor() as i32;
        let right = max_x.ceil() as i32;
        let top = min_y.floor() as i32;
        let bottom = max_y.ceil() as i32;
        if left < vp.pan_x || right > vp.pan_x + vp.vp_w {
            let center_x = left.saturating_add(right) / 2;
            next_x = center_x.saturating_sub(vp.vp_w / 2);
            if right.saturating_sub(left) <= vp.vp_w {
                next_x = next_x.clamp(right.saturating_sub(vp.vp_w), left);
            }
        }
        if top < vp.pan_y || bottom > vp.pan_y + vp.vp_h {
            let center_y = top.saturating_add(bottom) / 2;
            next_y = center_y.saturating_sub(vp.vp_h / 3);
            if bottom.saturating_sub(top) <= vp.vp_h {
                next_y = next_y.clamp(bottom.saturating_sub(vp.vp_h), top);
            }
        }
        let clamped = (next_x.clamp(0, vp.max_pan_x), next_y.clamp(0, vp.max_pan_y));
        self.pan = clamped;
        true
    }

    #[cfg(test)]
    pub(super) fn pan_offset(&self) -> (i32, i32) {
        self.pan
    }

    pub(super) fn scroll_wheel(
        &mut self,
        horizontal: i32,
        vertical: i32,
        facts: &PageFacts,
    ) -> bool {
        let dx = horizontal.signum() * SCROLL_PAN_STEP;
        let dy = vertical.signum() * SCROLL_PAN_STEP;
        self.pan_by(dx, dy, facts)
    }

    pub(super) fn on_page_change(&mut self) {
        self.cancel_pending();
        self.cache.clear();
        self.pan = (0, 0);
        self.dragging = false;
        self.budget_full = false;
        self.render_error = None;
    }

    pub(super) fn cancel_pending(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(pending) = self.pending.take() {
            pending.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Retire all cached and in-flight tiles (resize, view switch, focus/surface retirement, close).
    pub(super) fn retire(&mut self) {
        self.cancel_pending();
        self.cache.clear();
        self.dragging = false;
        self.budget_full = false;
    }

    pub(super) fn cancel_drag(&mut self) {
        self.dragging = false;
    }

    pub(super) fn pointer_move(
        &mut self,
        pixel: (i32, i32),
        facts: &PageFacts,
        glyphs: &[Glyph],
        selection: &mut Option<Selection>,
    ) -> bool {
        self.pointer_pixel = Some(pixel);
        if !self.dragging {
            return false;
        }
        let Some(vp) = self.last_viewport else {
            return false;
        };
        if let Some((pdf_x, pdf_y)) = vp.surface_pixel_to_pdf_point(facts, pixel.0, pixel.1)
            && let Some(offset) = hit_test_glyph(glyphs, pdf_x, pdf_y)
        {
            if let Some(sel) = selection.as_mut() {
                sel.focus = offset;
            } else {
                *selection = Some(Selection {
                    anchor: offset,
                    focus: offset,
                });
            }
            return true;
        }
        false
    }

    pub(super) fn pointer_button(
        &mut self,
        pressed: bool,
        cell: (u16, u16),
        facts: &PageFacts,
        glyphs: &[Glyph],
        selection: &mut Option<Selection>,
        caret: &mut Option<u32>,
    ) -> bool {
        let pixel = self.pointer_pixel.unwrap_or((
            i32::from(cell.0) * cell_w() + cell_w() / 2,
            i32::from(cell.1) * cell_h() + cell_h() / 2,
        ));
        if pressed {
            let Some(vp) = self.last_viewport else {
                return false;
            };
            if !vp.contains_surface_pixel(pixel.0, pixel.1) {
                self.dragging = false;
                return false;
            }
            if let Some((pdf_x, pdf_y)) = vp.surface_pixel_to_pdf_point(facts, pixel.0, pixel.1)
                && let Some(offset) = hit_test_glyph(glyphs, pdf_x, pdf_y)
            {
                self.dragging = true;
                *caret = Some(offset);
                *selection = Some(Selection {
                    anchor: offset,
                    focus: offset,
                });
                return true;
            }
            self.dragging = false;
            *selection = None;
            return true;
        }
        if self.dragging {
            self.dragging = false;
            if selection.is_some_and(|sel| sel.anchor == sel.focus) {
                *selection = None;
            }
            return true;
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn frame(
        &mut self,
        page_index: u32,
        facts: &PageFacts,
        glyphs: &[Glyph],
        selection: Option<Selection>,
        caret: Option<u32>,
        extra_overlays: &[PageOverlay],
        body: Rect,
        layer: &mut Vec<Placement>,
        worker_busy: bool,
    ) -> Option<TileRequest> {
        if body.is_empty() {
            self.retire();
            return None;
        }
        if self.viewport_area != Some(body) {
            self.viewport_area = Some(body);
            self.cancel_pending();
        }
        let vp = Viewport::compute(facts, body, self.zoom(), self.pan)?;
        self.pan = (vp.pan_x, vp.pan_y);
        self.last_viewport = Some(vp);

        // Drop tiles from another page or scale so high-zoom tiles are never hoarded.
        self.cache.retain(|entry| {
            entry.key.page == page_index
                && entry.key.tile.page_width == vp.page_width
                && entry.key.tile.page_height == vp.page_height
        });

        let visible = vp.visible_tiles();
        if self.pending.as_ref().is_some_and(|pending| {
            pending.key.page != page_index || !visible.contains(&pending.key.tile)
        }) {
            self.cancel_pending();
        }

        let mut exact_placements = Vec::new();
        let mut missing_tiles = Vec::new();
        for tile in &visible {
            let key = TileKey {
                page: page_index,
                tile: *tile,
            };
            if let Some(pos) = self.cache.iter().position(|entry| entry.key == key) {
                if let Some(entry) = self.cache.remove(pos) {
                    exact_placements.push(Placement::tile(
                        vp.origin_x + tile.x.cast_signed(),
                        vp.origin_y + tile.y.cast_signed(),
                        body,
                        Arc::clone(&entry.bitmap),
                    ));
                    self.cache.push_back(entry);
                }
            } else {
                missing_tiles.push(*tile);
            }
        }

        let mut tile_request = None;
        if let Some(&tile) = missing_tiles.first()
            && self.pending.is_none()
            && !worker_busy
            && self.render_error.is_none()
            && let Some(needed) = tile.byte_len()
        {
            let mut can_allocate = true;
            while Bitmap::available() < needed {
                let Some(evict) = self
                    .cache
                    .iter()
                    .position(|entry| !visible.contains(&entry.key.tile))
                else {
                    self.budget_full = true;
                    can_allocate = false;
                    break;
                };
                self.cache.remove(evict);
            }
            if can_allocate {
                if let Some(bitmap) = Bitmap::allocate(tile.width, tile.height) {
                    self.budget_full = false;
                    let cancel = Arc::new(AtomicBool::new(false));
                    let key = TileKey {
                        page: page_index,
                        tile,
                    };
                    let generation = self.generation;
                    self.pending = Some(PendingTile {
                        generation,
                        key,
                        bitmap,
                        cancel: Arc::clone(&cancel),
                    });
                    tile_request = Some(TileRequest {
                        page: page_index,
                        tile,
                        generation,
                        cancel,
                    });
                } else {
                    self.budget_full = true;
                }
            }
        }

        if !missing_tiles.is_empty() {
            for entry in &self.cache {
                if !visible.contains(&entry.key.tile)
                    && missing_tiles
                        .iter()
                        .any(|m| tiles_intersect(entry.key.tile, *m))
                {
                    layer.push(Placement::tile(
                        vp.origin_x + entry.key.tile.x.cast_signed(),
                        vp.origin_y + entry.key.tile.y.cast_signed(),
                        body,
                        Arc::clone(&entry.bitmap),
                    ));
                }
            }
        }
        layer.extend(exact_placements);

        // Composite page overlays (saved marks, search hits, active selection, caret) on top of tiles.
        for overlay in extra_overlays {
            if let Some((x, y, w, h)) = vp.pdf_rect_to_surface_box(facts, overlay.rect) {
                let rgba = match overlay.kind {
                    OverlayKind::Selection => SELECTION_RGBA,
                    OverlayKind::SearchHit => SEARCH_HIT_RGBA,
                    OverlayKind::SavedMark => SAVED_MARK_RGBA,
                };
                layer.push(Placement::tint(x, y, w, h, rgba, body));
            }
        }
        if let Some(sel) = selection {
            layer.extend(selection_overlays(
                glyphs,
                facts,
                sel.range(),
                &vp,
                body,
                SELECTION_RGBA,
            ));
        } else if let Some(caret_offset) = caret
            && let Some(glyph) = glyphs.iter().find(|g| g.offset == caret_offset)
            && let Some(rect) = glyph.bounds
            && let Some((x, y, _, h)) = vp.pdf_rect_to_surface_box(facts, rect)
        {
            layer.push(Placement::tint(x, y, 2, h, CARET_RGBA, body));
        }

        tile_request
    }

    pub(super) fn complete_tile(
        &mut self,
        page: u32,
        tile: Tile,
        generation: u64,
        result: Result<Vec<u8>, Error>,
    ) -> bool {
        let matches = self.pending.as_ref().is_some_and(|pending| {
            pending.generation == generation
                && pending.key == TileKey { page, tile }
                && !pending.cancel.load(Ordering::Relaxed)
        });
        if !matches {
            return false;
        }
        let Some(mut pending) = self.pending.take() else {
            return false;
        };
        match result {
            Ok(bgra) => {
                let dst = pending.bitmap.pixels_mut();
                if bgra.len() != dst.len() {
                    self.render_error = Some("This PDF tile had an unexpected size.".into());
                    return false;
                }
                for (out, src) in dst
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(bgra.as_chunks::<4>().0.iter())
                {
                    *out = [src[2], src[1], src[0], 255];
                }
                self.cache.push_back(TileEntry {
                    key: pending.key,
                    bitmap: Arc::new(pending.bitmap),
                });
                self.render_error = None;
                self.budget_full = false;
                true
            }
            Err(Error::Cancelled) => false,
            Err(error) => {
                self.render_error = Some(super::worker::message(error).into());
                false
            }
        }
    }
}

impl Drop for PageView {
    fn drop(&mut self) {
        self.retire();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wros_wayland::image::BITMAP_BUDGET;

    use crate::app::read::BITMAP_BUDGET_TEST_LOCK as BUDGET_TEST_LOCK;

    fn sample_facts(rotation: u32) -> PageFacts {
        let crop = PdfRect {
            left: 20.0,
            bottom: 40.0,
            right: 220.0,
            top: 440.0,
        };
        let (width, height) = if rotation.is_multiple_of(2) {
            (200.0, 400.0)
        } else {
            (400.0, 200.0)
        };
        PageFacts {
            crop,
            width,
            height,
            rotation,
            label: None,
            images: false,
            other_content: false,
        }
    }

    fn sample_glyphs() -> Vec<Glyph> {
        let word = "hello";
        word.chars()
            .enumerate()
            .map(|(i, ch)| Glyph {
                offset: u32::try_from(i).unwrap_or(0),
                value: ch,
                generated: false,
                bounds: Some(PdfRect {
                    left: 40.0 + i as f32 * 12.0,
                    bottom: 300.0,
                    right: 50.0 + i as f32 * 12.0,
                    top: 320.0,
                }),
            })
            .collect()
    }

    #[test]
    fn rotated_and_cropped_coordinates_round_trip_and_hit_test_same_span_as_fitted_text() {
        let glyphs = sample_glyphs();
        let area = Rect::new(2, 3, 60, 20);
        for rotation in 0..4 {
            let facts = sample_facts(rotation);
            let Some(vp) = Viewport::compute(&facts, area, 1.0, (0, 0)) else {
                panic!("viewport must be valid for rotation {rotation}");
            };
            // Convert first and last glyph centers to surface pixels, then hit-test back.
            let Some(first_rect) = glyphs[0].bounds else {
                panic!("first glyph missing bounds");
            };
            let Some(last_rect) = glyphs[4].bounds else {
                panic!("last glyph missing bounds");
            };
            let Some((x0, y0, w0, h0)) = vp.pdf_rect_to_surface_box(&facts, first_rect) else {
                panic!("first glyph box failed for rotation {rotation}");
            };
            let Some((x1, y1, w1, h1)) = vp.pdf_rect_to_surface_box(&facts, last_rect) else {
                panic!("last glyph box failed for rotation {rotation}");
            };
            let Some((px0, py0)) = vp.surface_pixel_to_pdf_point(
                &facts,
                x0 + w0.cast_signed() / 2,
                y0 + h0.cast_signed() / 2,
            ) else {
                panic!("inverse point 0 failed for rotation {rotation}");
            };
            let Some((px1, py1)) = vp.surface_pixel_to_pdf_point(
                &facts,
                x1 + w1.cast_signed() / 2,
                y1 + h1.cast_signed() / 2,
            ) else {
                panic!("inverse point 1 failed for rotation {rotation}");
            };
            let start = hit_test_glyph(&glyphs, px0, py0);
            let end = hit_test_glyph(&glyphs, px1, py1);
            assert_eq!(start, Some(0), "rotation {rotation}");
            assert_eq!(end, Some(4), "rotation {rotation}");
            assert_eq!(selected_text(&glyphs, 0, 4), "hello");
        }
    }

    #[test]
    fn clipped_tiles_cover_viewport_and_respect_max_tile_edge() {
        let facts = sample_facts(1); // 400x200 rotated
        let area = Rect::new(0, 4, 100, 30); // 800x480 px
        let Some(vp) = Viewport::compute(&facts, area, 3.0, (200, 100)) else {
            panic!("viewport must be valid");
        };
        let tiles = vp.visible_tiles();
        assert!(!tiles.is_empty());
        for tile in &tiles {
            assert!(tile.width <= MAX_TILE_EDGE);
            assert!(tile.height <= MAX_TILE_EDGE);
            assert!(tile.x + tile.width <= vp.page_width);
            assert!(tile.y + tile.height <= vp.page_height);
            assert!(tile.byte_len().is_some());
        }
    }

    #[test]
    fn stale_and_retired_tile_replies_never_reappear_after_resize_or_retire() {
        let _guard = BUDGET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let facts = sample_facts(0);
        let glyphs = sample_glyphs();
        let mut view = PageView::default();
        let mut layer = Vec::new();
        let area1 = Rect::new(0, 4, 60, 20);
        let Some(req1) = view.frame(
            0,
            &facts,
            &glyphs,
            None,
            None,
            &[],
            area1,
            &mut layer,
            false,
        ) else {
            panic!("expected initial tile request");
        };
        let bytes = vec![200u8; req1.tile.byte_len().unwrap_or(0)];

        // Resize before req1 finishes: req1 is retired and its reply must be discarded.
        let area2 = Rect::new(0, 4, 80, 25);
        layer.clear();
        let Some(req2) = view.frame(
            0,
            &facts,
            &glyphs,
            None,
            None,
            &[],
            area2,
            &mut layer,
            false,
        ) else {
            panic!("expected new tile request after resize");
        };
        assert_ne!(req1.generation, req2.generation);
        assert!(req1.cancel.load(Ordering::Relaxed));
        assert!(!view.complete_tile(req1.page, req1.tile, req1.generation, Ok(bytes)));
        assert!(view.cache.is_empty());

        // Focus/surface retirement before req2 finishes: req2 must also be discarded and budget freed.
        let bytes2 = vec![180u8; req2.tile.byte_len().unwrap_or(0)];
        view.retire();
        assert!(req2.cancel.load(Ordering::Relaxed));
        assert!(!view.complete_tile(req2.page, req2.tile, req2.generation, Ok(bytes2)));
        assert!(view.cache.is_empty());
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);
    }

    #[test]
    fn high_zoom_allocation_eviction_and_budget_hold_across_pans() {
        let _guard = BUDGET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);
        let facts = sample_facts(0);
        let glyphs = sample_glyphs();
        let mut view = PageView::default();
        let area = Rect::new(0, 4, 80, 24); // 640x384 viewport

        // Prime viewport and zoom to 8x (high zoom: many 512x512 = 1 MiB tiles).
        let mut layer = Vec::new();
        let _ = view.frame(0, &facts, &glyphs, None, None, &[], area, &mut layer, true);
        for _ in 0..ZOOM_LEVELS.len() {
            view.zoom_in(&facts);
        }
        assert_eq!(view.zoom(), 8.0);

        // Pan across 12 distinct positions (would exceed 8 MiB without eviction) and complete tiles.
        for step in 0..12 {
            view.pan_by(0, 350, &facts);
            for _ in 0..6 {
                layer.clear();
                let Some(req) =
                    view.frame(0, &facts, &glyphs, None, None, &[], area, &mut layer, false)
                else {
                    break;
                };
                // In-flight tile is charged BEFORE queuing work.
                assert!(Bitmap::available() < BITMAP_BUDGET);
                let len = req.tile.byte_len().unwrap_or(0);
                let bgra = vec![u8::try_from((step * 17) & 0xff).unwrap_or(0); len];
                assert!(view.complete_tile(req.page, req.tile, req.generation, Ok(bgra)));
            }
            assert!(Bitmap::available() <= BITMAP_BUDGET);
        }
        // Retiring drops all cached tiles and returns every byte to the shared 8 MiB budget.
        layer.clear();
        view.retire();
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);
    }

    #[test]
    fn four_x_zoom_panned_edge_tiles_draw_every_visible_pixel_within_budget() {
        use wros_wayland::image::PlacementKind;

        let _guard = BUDGET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);

        // Square page in a 1360x704 px pane (170x44 cells at 8x16) at 4x zoom, panned to (432, 432).
        // Unclipped 512x512 tiles would intersect 4x3 = 12 tiles (12 MiB > 8 MiB budget).
        let facts = PageFacts {
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 500.0,
                top: 500.0,
            },
            width: 500.0,
            height: 500.0,
            rotation: 0,
            label: None,
            images: false,
            other_content: false,
        };
        let glyphs = Vec::new();
        let mut view = PageView::default();
        let area = Rect::new(0, 4, 170, 44);
        assert_eq!(i32::from(area.width) * cell_w(), 1360);
        assert_eq!(i32::from(area.height) * cell_h(), 704);

        let mut layer = Vec::new();
        let _ = view.frame(0, &facts, &glyphs, None, None, &[], area, &mut layer, true);
        while view.zoom() < 4.0 {
            view.zoom_in(&facts);
        }
        assert_eq!(view.zoom(), 4.0);
        view.pan = (432, 432);

        for _ in 0..64 {
            layer.clear();
            let Some(req) =
                view.frame(0, &facts, &glyphs, None, None, &[], area, &mut layer, false)
            else {
                break;
            };
            let len = req.tile.byte_len().unwrap_or(0);
            let bgra = vec![240u8; len];
            assert!(view.complete_tile(req.page, req.tile, req.generation, Ok(bgra)));
        }

        // One final frame to populate `layer` with all completed tiles.
        layer.clear();
        let next = view.frame(0, &facts, &glyphs, None, None, &[], area, &mut layer, false);
        assert!(next.is_none(), "all visible tiles should be drawn");
        assert!(
            !view.budget_full,
            "8 MiB bitmap budget should not be exhausted"
        );
        assert!(view.render_error.is_none());
        assert!(!view.tile_pending());

        let Some(vp) = view.last_viewport else {
            panic!("viewport must be recorded");
        };
        assert_eq!((vp.vp_w, vp.vp_h), (1360, 704));
        assert_eq!((vp.pan_x, vp.pan_y), (432, 432));

        let mut rects: Vec<(i32, i32, i32, i32)> = Vec::new();
        let mut covered_pixels: u64 = 0;
        for placement in &layer {
            if let PlacementKind::Tile { x, y, bitmap } = &placement.kind {
                let (w, h) = bitmap.size();
                let x0 = *x;
                let y0 = *y;
                let x1 = x0 + w.cast_signed();
                let y1 = y0 + h.cast_signed();
                assert!(
                    x0 >= vp.vp_x
                        && y0 >= vp.vp_y
                        && x1 <= vp.vp_x + vp.vp_w
                        && y1 <= vp.vp_y + vp.vp_h,
                    "tile ({x0}, {y0})..({x1}, {y1}) extends outside viewport ({}, {})..({}, {})",
                    vp.vp_x,
                    vp.vp_y,
                    vp.vp_x + vp.vp_w,
                    vp.vp_y + vp.vp_h
                );
                for &(ox0, oy0, ox1, oy1) in &rects {
                    let overlaps = x0 < ox1 && x1 > ox0 && y0 < oy1 && y1 > oy0;
                    assert!(!overlaps, "placed tiles must not overlap");
                }
                rects.push((x0, y0, x1, y1));
                covered_pixels += u64::from(w) * u64::from(h);
            }
        }
        assert_eq!(
            covered_pixels,
            1360 * 704,
            "every visible pixel in the 1360x704 viewport must be drawn"
        );
        assert!(
            BITMAP_BUDGET - Bitmap::available() <= 1360 * 704 * 4,
            "bitmap budget must not be spent on off-screen pixels"
        );

        layer.clear();
        view.retire();
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);
    }

    #[test]
    fn rc36_cr249_009() {
        let facts = PageFacts {
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 50_000.0,
                top: 50_000.0,
            },
            width: 50_000.0,
            height: 50_000.0,
            rotation: 0,
            label: None,
            images: false,
            other_content: false,
        };
        let area = Rect::new(0, 0, 80, 24);
        let vp = Viewport::compute(&facts, area, 1.0, (0, 0)).expect("viewport");
        assert!(vp.page_width <= 640);
        assert!(vp.page_height <= 384);
        assert_eq!(vp.max_pan_x, 0);
        assert_eq!(vp.max_pan_y, 0);
    }

    #[test]
    fn rc36_cr249_076() {
        let _guard = BUDGET_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);
        let facts = PageFacts {
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 500.0,
                top: 500.0,
            },
            width: 500.0,
            height: 500.0,
            rotation: 0,
            label: None,
            images: false,
            other_content: false,
        };
        let glyphs = Vec::new();
        let mut view = PageView::default();
        let area = Rect::new(0, 0, 80, 24);
        let mut layer = Vec::new();
        let _ = view.frame(0, &facts, &glyphs, None, None, &[], area, &mut layer, true);
        while view.zoom() < 4.0 {
            view.zoom_in(&facts);
        }
        view.pan = (432, 432);
        for _ in 0..16 {
            layer.clear();
            let Some(req) =
                view.frame(0, &facts, &glyphs, None, None, &[], area, &mut layer, false)
            else {
                break;
            };
            let bgra = vec![200u8; req.tile.byte_len().unwrap_or(0)];
            assert!(view.complete_tile(req.page, req.tile, req.generation, Ok(bgra)));
        }
        assert!(view.scroll_wheel(0, 1, &facts));
        assert_eq!(view.pan.1, 480);
        layer.clear();
        let req = view.frame(0, &facts, &glyphs, None, None, &[], area, &mut layer, false);
        assert!(req.is_some());
        assert!(layer.iter().any(|p| p.bitmap().is_some()));
        layer.clear();
        view.retire();
        assert_eq!(Bitmap::available(), BITMAP_BUDGET);
    }

    #[test]
    #[allow(clippy::cast_possible_truncation)]
    fn rc36_cr256_4952765790_pan_to_pdf_rect_keeps_fitting_rect_inside_pane() {
        let facts = PageFacts {
            label: None,
            width: 500.0,
            height: 500.0,
            rotation: 0,
            crop: PdfRect {
                left: 0.0,
                bottom: 0.0,
                right: 500.0,
                top: 500.0,
            },
            images: false,
            other_content: false,
        };
        let area = Rect::new(0, 0, 80, 24);
        let mut view = PageView::default();
        // Zoom to 8x on the 500pt square page.
        view.zoom_index = ZOOM_LEVELS.len() - 1;
        let rect = PdfRect {
            left: 100.0,
            bottom: 200.0,
            right: 120.0,
            top: 250.0,
        };
        assert!(view.pan_to_pdf_rect(rect, &facts, area));
        let vp = Viewport::compute(&facts, area, view.zoom(), view.pan_offset()).expect("vp");
        let (_, top_y) = vp
            .pdf_point_to_page_pixel(&facts, rect.left, rect.top)
            .expect("top");
        let (_, bot_y) = vp
            .pdf_point_to_page_pixel(&facts, rect.left, rect.bottom)
            .expect("bottom");
        let rect_top = top_y.min(bot_y).floor() as i32;
        let rect_bottom = top_y.max(bot_y).ceil() as i32;
        assert!(
            rect_bottom - rect_top <= vp.vp_h,
            "test fixture assumes rect fits vertically"
        );
        assert!(
            vp.pan_y <= rect_top && rect_bottom <= vp.pan_y + vp.vp_h,
            "fitting rect [{rect_top}..{rect_bottom}] must stay fully inside viewport [{}..{}]",
            vp.pan_y,
            vp.pan_y + vp.vp_h
        );
    }
}
