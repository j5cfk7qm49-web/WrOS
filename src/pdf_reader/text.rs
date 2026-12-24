//! Versioned per-page character layer, fitted-text projection, hyphen-aware search,
//! and crop-relative anchor geometry.

use std::collections::HashSet;

use super::{Glyph, PageFacts, Rect};

pub const TEXT_LAYER_VERSION: u32 = 1;
pub const MAX_ANCHOR_RECTS: usize = 64;
pub const MAX_SEARCH_HITS: usize = 200;
pub const MAX_QUERY_CHARS: usize = 256;

/// Visual-space rectangle with a top-left origin after applying crop and rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
struct VisualRect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl VisualRect {
    fn from_pdf(rect: Rect, crop: Rect, rotation: u32) -> Self {
        let clamped = Rect {
            left: rect.left.clamp(crop.left, crop.right),
            bottom: rect.bottom.clamp(crop.bottom, crop.top),
            right: rect.right.clamp(crop.left, crop.right),
            top: rect.top.clamp(crop.bottom, crop.top),
        };
        let (left, top, right, bottom) = match rotation % 4 {
            1 => (
                clamped.bottom - crop.bottom,
                clamped.left - crop.left,
                clamped.top - crop.bottom,
                clamped.right - crop.left,
            ),
            2 => (
                crop.right - clamped.right,
                clamped.bottom - crop.bottom,
                crop.right - clamped.left,
                clamped.top - crop.bottom,
            ),
            3 => (
                crop.top - clamped.top,
                crop.right - clamped.right,
                crop.top - clamped.bottom,
                crop.right - clamped.left,
            ),
            _ => (
                clamped.left - crop.left,
                crop.top - clamped.top,
                clamped.right - crop.left,
                crop.top - clamped.bottom,
            ),
        };
        Self {
            left: left.min(right),
            top: top.min(bottom),
            right: left.max(right),
            bottom: top.max(bottom),
        }
    }

    fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// Unrotated crop-relative PDF rectangle, clamped to the page crop box.
pub fn crop_relative_rect(rect: Rect, crop: Rect) -> Option<Rect> {
    if !rect.valid() || !crop.has_area() || !rect.intersects(crop) {
        return None;
    }
    let left = (rect.left.max(crop.left) - crop.left).max(0.0);
    let bottom = (rect.bottom.max(crop.bottom) - crop.bottom).max(0.0);
    let right = (rect.right.min(crop.right) - crop.left).max(left);
    let top = (rect.top.min(crop.top) - crop.bottom).max(bottom);
    let relative = Rect {
        left,
        bottom,
        right,
        top,
    };
    relative.has_area().then_some(relative)
}

/// Bounded, versioned canonical character layer for one physical PDF page.
#[derive(Clone, Debug)]
pub struct PageTextLayer {
    pub version: u32,
    pub crop: Rect,
    pub width: f32,
    pub rotation: u32,
    pub glyphs: Vec<Glyph>,
}

impl PageTextLayer {
    pub fn from_page(facts: &PageFacts, glyphs: Vec<Glyph>) -> Self {
        let crop = if facts.crop.right > facts.crop.left && facts.crop.top > facts.crop.bottom {
            facts.crop
        } else {
            Rect {
                left: 0.0,
                bottom: 0.0,
                right: facts.width,
                top: facts.height,
            }
        };
        Self {
            version: TEXT_LAYER_VERSION,
            crop,
            width: facts.width,
            rotation: facts.rotation,
            glyphs,
        }
    }

    pub fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.glyphs.len() * std::mem::size_of::<Glyph>()
    }
}

/// Whether fitted reading order is confident or uncertain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutOrder {
    Confident,
    Uncertain(LayoutNotice),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayoutNotice {
    Table,
    Vertical,
    UncertainOrder,
}

impl LayoutNotice {
    pub fn message(self) -> &'static str {
        match self {
            Self::Table => "Fitted text · Table layout may lose structure.",
            Self::Vertical => "Fitted text · Vertical text may lose layout.",
            Self::UncertainOrder => "Fitted text · Reading order on this page is uncertain.",
        }
    }
}

/// Classification of one character in the fitted-text projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
    Literal,
    LineEndHyphen,
    LineBreak,
    GeneratedSpace,
}

/// One projected character in fitted text mapped back to the character layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FittedUnit {
    pub ch: char,
    pub byte_offset: usize,
    pub kind: UnitKind,
    pub glyph_index: Option<usize>,
    pub source_offset: Option<u32>,
}

/// Crop-relative anchor geometry in unrotated PDF coordinates for a text span.
#[derive(Clone, Debug, PartialEq)]
pub struct AnchorGeometry {
    pub layer_version: u32,
    pub crop: Rect,
    pub rotation: u32,
    pub source_start: u32,
    pub source_end: u32,
    pub rects: Vec<Rect>,
}

/// One search hit on a physical page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageMatch {
    pub fitted_start: usize,
    pub fitted_end: usize,
    pub source_start: u32,
    pub source_end: u32,
    pub snippet: String,
}

/// Fitted-text projection with a bidirectional map back to `PageTextLayer`.
#[derive(Clone, Debug)]
pub struct FittedText {
    pub text: String,
    pub units: Vec<FittedUnit>,
    pub order: LayoutOrder,
    source_offsets: Vec<u32>,
}

impl FittedText {
    pub fn project(layer: &PageTextLayer) -> Self {
        let mut lines = segment_source_lines(layer);
        if lines.is_empty() {
            return Self {
                text: String::new(),
                units: Vec::new(),
                order: LayoutOrder::Confident,
                source_offsets: Vec::new(),
            };
        }

        let order = classify_and_order_lines(&mut lines, layer.width);
        let median_leading = median_line_leading(&lines);

        let mut text = String::new();
        let mut units = Vec::new();
        let mut prev_line_box: Option<VisualRect> = None;

        for (line_idx, line) in lines.iter().enumerate() {
            if line_idx > 0 {
                let extra_break = should_insert_paragraph_break(
                    prev_line_box,
                    line.visual,
                    median_leading,
                    order,
                );
                let break_glyph = line.leading_break_glyph;
                push_unit(
                    &mut text,
                    &mut units,
                    '\n',
                    UnitKind::LineBreak,
                    break_glyph,
                    break_glyph.and_then(|i| layer.glyphs.get(i).map(|g| g.offset)),
                );
                if extra_break {
                    push_unit(
                        &mut text,
                        &mut units,
                        '\n',
                        UnitKind::LineBreak,
                        break_glyph,
                        break_glyph.and_then(|i| layer.glyphs.get(i).map(|g| g.offset)),
                    );
                }
            }
            for &glyph_idx in &line.glyph_indices {
                let glyph = &layer.glyphs[glyph_idx];
                match glyph.value {
                    '\u{2}' => {
                        push_unit(
                            &mut text,
                            &mut units,
                            '-',
                            UnitKind::LineEndHyphen,
                            Some(glyph_idx),
                            Some(glyph.offset),
                        );
                    }
                    '\r' | '\n' => {}
                    value if glyph.bounds.is_some() || glyph.generated => {
                        let kind = if glyph.generated && value.is_whitespace() {
                            UnitKind::GeneratedSpace
                        } else {
                            UnitKind::Literal
                        };
                        push_unit(
                            &mut text,
                            &mut units,
                            value,
                            kind,
                            Some(glyph_idx),
                            Some(glyph.offset),
                        );
                    }
                    _ => {}
                }
            }
            if line.visual.is_some() {
                prev_line_box = line.visual;
            }
        }

        let mut source_offsets: Vec<u32> = units
            .iter()
            .filter(|unit| unit.kind != UnitKind::LineBreak)
            .filter_map(|unit| unit.source_offset)
            .collect();
        source_offsets.sort_unstable();
        source_offsets.dedup();
        Self {
            text,
            units,
            order,
            source_offsets,
        }
    }

    pub fn is_usable(&self) -> bool {
        !self.text.trim().is_empty()
    }

    pub fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.text.capacity()
            + self.units.len() * std::mem::size_of::<FittedUnit>()
            + self.source_offsets.len() * std::mem::size_of::<u32>()
    }

    /// Conservative copy of a fitted character range `start..end`.
    /// Line-end hyphens (`U+0002`) stay visible `-` and join the broken word.
    pub fn copy_span(&self, start: usize, end: usize) -> String {
        let end = end.min(self.units.len());
        let start = start.min(end);
        let mut out = String::new();
        for unit in &self.units[start..end] {
            out.push(unit.ch);
        }
        out
    }

    /// Canonical `(source_start, source_end)` PDFium character offsets for `start..end`.
    pub fn source_span(&self, start: usize, end: usize) -> Option<(u32, u32)> {
        let end = end.min(self.units.len());
        let start = start.min(end);
        let mut min_off = u32::MAX;
        let mut max_off = 0u32;
        let mut found = false;
        for unit in &self.units[start..end] {
            if let Some(off) = unit.source_offset
                && unit.kind != UnitKind::LineBreak
            {
                min_off = min_off.min(off);
                max_off = max_off.max(off);
                found = true;
            }
        }
        found.then_some((min_off, max_off))
    }

    /// Exact inclusive `(source_start, source_end)` PDFium character offset spans for `start..end`.
    ///
    /// Keeps a single span whenever no unselected non-line-break unit on the page sits between
    /// the selected offsets, and splits into disjoint spans when reordered columns interleave
    /// unselected text in native PDF order.
    pub fn source_spans(&self, start: usize, end: usize) -> Vec<(u32, u32)> {
        let end = end.min(self.units.len());
        let start = start.min(end);
        let mut selected = Vec::new();
        for unit in &self.units[start..end] {
            if unit.kind == UnitKind::LineBreak {
                continue;
            }
            if let Some(off) = unit.source_offset {
                selected.push(off);
            }
        }
        if selected.is_empty() {
            return Vec::new();
        }
        selected.sort_unstable();
        selected.dedup();

        let mut spans = Vec::new();
        let mut run_start = selected[0];
        let mut run_end = selected[0];
        let mut prev_pos = self.source_offsets.binary_search(&run_end).ok();
        for &off in &selected[1..] {
            let next_pos = self.source_offsets.binary_search(&off).ok();
            let has_gap = match (prev_pos, next_pos) {
                (Some(p), Some(n)) => n != p + 1,
                _ => true,
            };
            if has_gap {
                spans.push((run_start, run_end));
                run_start = off;
                run_end = off;
            } else {
                run_end = off;
            }
            prev_pos = next_pos;
        }
        spans.push((run_start, run_end));
        spans
    }

    /// Map a canonical `(source_start, source_end)` offset pair back to a fitted range.
    #[allow(dead_code)] // Used by integration tests (tests/pdf_reader.rs).
    pub fn fitted_span_for_source(
        &self,
        source_start: u32,
        source_end: u32,
    ) -> Option<(usize, usize)> {
        self.fitted_span_for_source_spans(&[(source_start, source_end)])
    }

    /// Map one or more inclusive `(source_start, source_end)` offset spans back to a fitted range.
    pub fn fitted_span_for_source_spans(&self, spans: &[(u32, u32)]) -> Option<(usize, usize)> {
        if spans.is_empty() {
            return None;
        }
        let mut first = None;
        let mut last = None;
        for (idx, unit) in self.units.iter().enumerate() {
            if let Some(off) = unit.source_offset
                && unit.kind != UnitKind::LineBreak
                && spans.iter().any(|&(s, e)| off >= s && off <= e)
            {
                if first.is_none() {
                    first = Some(idx);
                }
                last = Some(idx + 1);
            }
        }
        first.zip(last)
    }

    /// Map one or more inclusive `(source_start, source_end)` spans to maximal contiguous fitted
    /// ranges, bridging line breaks between adjacent matching lines without pulling in unmatched
    /// text.
    pub fn fitted_ranges_for_source_spans(&self, spans: &[(u32, u32)]) -> Vec<(usize, usize)> {
        if spans.is_empty() {
            return Vec::new();
        }
        let mut ranges = Vec::new();
        let mut run_start: Option<usize> = None;
        let mut last_match_end: Option<usize> = None;
        for (idx, unit) in self.units.iter().enumerate() {
            if unit.kind == UnitKind::LineBreak {
                continue;
            }
            let matched = unit
                .source_offset
                .is_some_and(|off| spans.iter().any(|&(s, e)| off >= s && off <= e));
            if matched {
                if run_start.is_none() {
                    run_start = Some(idx);
                }
                last_match_end = Some(idx + 1);
            } else if let (Some(start), Some(end)) = (run_start.take(), last_match_end.take()) {
                ranges.push((start, end));
            }
        }
        if let (Some(start), Some(end)) = (run_start, last_match_end) {
            ranges.push((start, end));
        }
        ranges
    }

    /// Unrotated PDF glyph rectangles for the exact fitted units in `start..end`.
    pub fn unit_bounds<'a>(
        &'a self,
        layer: &'a PageTextLayer,
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = Rect> + 'a {
        let end = end.min(self.units.len());
        let start = start.min(end);
        self.units[start..end].iter().filter_map(move |unit| {
            if unit.kind == UnitKind::LineBreak {
                return None;
            }
            let glyph_idx = unit.glyph_index?;
            layer.glyphs.get(glyph_idx)?.bounds
        })
    }

    /// Compute bounded, unrotated crop-relative PDF anchor rectangles for `start..end`.
    pub fn anchor_geometry(
        &self,
        layer: &PageTextLayer,
        start: usize,
        end: usize,
    ) -> Option<AnchorGeometry> {
        let (source_start, source_end) = self.source_span(start, end)?;
        let end = end.min(self.units.len());
        let start = start.min(end);

        let mut rects: Vec<Rect> = Vec::new();
        for unit in &self.units[start..end] {
            if unit.kind == UnitKind::LineBreak {
                continue;
            }
            let Some(glyph_idx) = unit.glyph_index else {
                continue;
            };
            let Some(raw) = layer.glyphs.get(glyph_idx).and_then(|g| g.bounds) else {
                continue;
            };
            let Some(rel) = crop_relative_rect(raw, layer.crop) else {
                continue;
            };
            if let Some(last) = rects.last_mut()
                && can_merge_anchor_rects(*last, rel, layer.rotation)
            {
                *last = Rect {
                    left: last.left.min(rel.left),
                    bottom: last.bottom.min(rel.bottom),
                    right: last.right.max(rel.right),
                    top: last.top.max(rel.top),
                };
            } else {
                rects.push(rel);
            }
        }

        if rects.is_empty() {
            return None;
        }
        coalesce_rects(&mut rects, MAX_ANCHOR_RECTS);

        Some(AnchorGeometry {
            layer_version: layer.version,
            crop: layer.crop,
            rotation: layer.rotation,
            source_start,
            source_end,
            rects,
        })
    }

    /// Bounded hyphen-aware search over the projected fitted text.
    ///
    /// At `UnitKind::LineEndHyphen` (`U+0002`), both the hyphenated and de-hyphenated
    /// spellings match the same original source span. Ordinary mid-line hyphens stay literal.
    #[cfg(test)]
    pub fn search(&self, query: &str, max_hits: usize) -> Vec<PageMatch> {
        self.search_with_cancel(query, max_hits, || false).0
    }

    pub fn search_with_cancel(
        &self,
        query: &str,
        max_hits: usize,
        cancelled: impl Fn() -> bool,
    ) -> (Vec<PageMatch>, bool) {
        let needle = normalize_query(query);
        if needle.is_empty() || max_hits == 0 || self.units.is_empty() {
            return (Vec::new(), true);
        }
        let mut matches = Vec::new();
        let mut seen_spans: HashSet<Vec<(u32, u32)>> = HashSet::new();
        let mut scratch = MatchScratch::new(needle.len());
        let mut pos = 0;
        let mut completed = true;
        while pos < self.units.len() && matches.len() < max_hits {
            if cancelled() {
                completed = false;
                break;
            }
            if matches!(
                self.units[pos].kind,
                UnitKind::LineBreak | UnitKind::LineEndHyphen
            ) {
                pos += 1;
                continue;
            }
            if let Some(end) = match_from(&self.units, pos, &needle, &mut scratch) {
                let spans = self.source_spans(pos, end);
                if let (Some(&(source_start, _)), Some(&(_, source_end))) =
                    (spans.first(), spans.last())
                    && seen_spans.insert(spans)
                {
                    matches.push(PageMatch {
                        fitted_start: pos,
                        fitted_end: end,
                        source_start,
                        source_end,
                        snippet: make_snippet(&self.units, pos, end),
                    });
                }
                pos = end.max(pos + 1);
            } else {
                pos += 1;
            }
        }
        (matches, completed)
    }
}

fn push_unit(
    text: &mut String,
    units: &mut Vec<FittedUnit>,
    ch: char,
    kind: UnitKind,
    glyph_index: Option<usize>,
    source_offset: Option<u32>,
) {
    let byte_offset = text.len();
    text.push(ch);
    units.push(FittedUnit {
        ch,
        byte_offset,
        kind,
        glyph_index,
        source_offset,
    });
}

struct SourceLine {
    glyph_indices: Vec<usize>,
    leading_break_glyph: Option<usize>,
    visual: Option<VisualRect>,
    vertical_steps: usize,
    horizontal_steps: usize,
    wide_gaps: Vec<f32>,
}

fn segment_source_lines(layer: &PageTextLayer) -> Vec<SourceLine> {
    let mut lines = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut leading_break: Option<usize> = None;
    let mut after_hyphen = false;
    let mut prev_carriage = false;

    for (idx, glyph) in layer.glyphs.iter().enumerate() {
        match glyph.value {
            '\u{2}' => {
                current.push(idx);
                after_hyphen = true;
            }
            '\r' | '\n' if glyph.generated => {
                if after_hyphen {
                    // Join the source line break immediately following a U+0002 hyphen marker.
                    if glyph.value == '\n' {
                        after_hyphen = false;
                    }
                } else if !(glyph.value == '\n' && prev_carriage) {
                    if !current.is_empty() {
                        lines.push(build_source_line(
                            layer,
                            std::mem::take(&mut current),
                            leading_break.take(),
                        ));
                    }
                    leading_break = Some(idx);
                }
            }
            _ if glyph.bounds.is_some() || glyph.generated => {
                current.push(idx);
                after_hyphen = false;
            }
            _ => {}
        }
        prev_carriage = glyph.value == '\r';
    }
    if !current.is_empty() {
        lines.push(build_source_line(layer, current, leading_break));
    }
    lines
}

fn build_source_line(
    layer: &PageTextLayer,
    glyph_indices: Vec<usize>,
    leading_break_glyph: Option<usize>,
) -> SourceLine {
    let mut visual: Option<VisualRect> = None;
    let mut prev_visible: Option<VisualRect> = None;
    let mut vertical_steps = 0usize;
    let mut horizontal_steps = 0usize;
    let mut widths = Vec::new();
    let mut gaps = Vec::new();

    for &idx in &glyph_indices {
        let glyph = &layer.glyphs[idx];
        if glyph.value.is_whitespace() {
            continue;
        }
        let Some(raw) = glyph.bounds else {
            continue;
        };
        let v = VisualRect::from_pdf(raw, layer.crop, layer.rotation);
        visual = Some(match visual {
            Some(acc) => acc.union(v),
            None => v,
        });
        if v.width() > 0.0 {
            widths.push(v.width());
        }
        if let Some(prev) = prev_visible {
            let dx = (v.left - prev.left).abs();
            let dy = (v.top - prev.top).abs();
            if dy > dx * 1.5 && dy > 2.0 {
                vertical_steps += 1;
            } else if dx > 0.5 {
                horizontal_steps += 1;
            }
            let h_gap = v.left - prev.right;
            if h_gap > 0.0 && dy < prev.height().max(v.height()).max(4.0) {
                gaps.push((h_gap, v.left));
            }
        }
        prev_visible = Some(v);
    }

    let avg_width = if widths.is_empty() {
        6.0
    } else {
        widths.iter().sum::<f32>() / widths.len() as f32
    };
    let gap_threshold = (avg_width * 3.5).max(20.0);
    let wide_gaps = gaps
        .into_iter()
        .filter(|(gap, _)| *gap >= gap_threshold)
        .map(|(_, x)| x)
        .collect();

    SourceLine {
        glyph_indices,
        leading_break_glyph,
        visual,
        vertical_steps,
        horizontal_steps,
        wide_gaps,
    }
}

fn classify_and_order_lines(lines: &mut [SourceLine], page_width: f32) -> LayoutOrder {
    // 1. Detect vertical writing (e.g. Traditional Chinese vertical columns).
    let total_vertical: usize = lines.iter().map(|l| l.vertical_steps).sum();
    let total_horizontal: usize = lines.iter().map(|l| l.horizontal_steps).sum();
    if total_vertical >= 4 && total_vertical > total_horizontal * 2 {
        return LayoutOrder::Uncertain(LayoutNotice::Vertical);
    }

    // 2. Detect table-like rows (at least 2 rows with wide horizontal gaps at aligned columns).
    let wide_gap_rows = lines.iter().filter(|l| !l.wide_gaps.is_empty()).count();
    if wide_gap_rows >= 2 {
        return LayoutOrder::Uncertain(LayoutNotice::Table);
    }

    // 3. Check for cleanly separable two-column layout.
    if let Some(gutter_x) = find_clean_two_column_gutter(lines, page_width) {
        let mut left_col = Vec::new();
        let mut right_col = Vec::new();
        for (idx, line) in lines.iter().enumerate() {
            let is_right = line.visual.is_some_and(|v| v.left >= gutter_x);
            if is_right {
                right_col.push(idx);
            } else {
                left_col.push(idx);
            }
        }
        if left_col.len() >= 2 && right_col.len() >= 2 {
            left_col.sort_by(|&a, &b| compare_line_top(lines[a].visual, lines[b].visual, a, b));
            right_col.sort_by(|&a, &b| compare_line_top(lines[a].visual, lines[b].visual, a, b));
            let order: Vec<usize> = left_col.into_iter().chain(right_col).collect();
            apply_permutation(lines, &order);
            return LayoutOrder::Confident;
        }
    }

    // 4. Detect uncertain reading order (multiple backward vertical jumps without clean columns).
    let mut backward_jumps = 0usize;
    let mut prev_top: Option<f32> = None;
    for line in lines.iter() {
        if let Some(v) = line.visual {
            if let Some(pt) = prev_top
                && v.top + v.height().max(8.0) < pt
            {
                backward_jumps += 1;
            }
            prev_top = Some(v.top);
        }
    }
    if backward_jumps >= 2 {
        return LayoutOrder::Uncertain(LayoutNotice::UncertainOrder);
    }

    LayoutOrder::Confident
}

fn find_clean_two_column_gutter(lines: &[SourceLine], page_width: f32) -> Option<f32> {
    if page_width <= 0.0 || lines.len() < 4 {
        return None;
    }
    // Search candidate split points across the middle band (30%..70% of page width).
    let mut best: Option<(f32, f32)> = None;
    let steps = 40;
    for i in 0..=steps {
        let x = page_width * (0.30 + 0.40 * (i as f32 / steps as f32));
        let mut left_max = 0.0f32;
        let mut right_min = page_width;
        let mut left_count = 0usize;
        let mut right_count = 0usize;
        let mut crossed = false;
        for line in lines {
            let Some(v) = line.visual else {
                continue;
            };
            if v.right <= x {
                left_count += 1;
                left_max = left_max.max(v.right);
            } else if v.left >= x {
                right_count += 1;
                right_min = right_min.min(v.left);
            } else {
                crossed = true;
                break;
            }
        }
        if !crossed && left_count >= 2 && right_count >= 2 {
            let gutter = right_min - left_max;
            if gutter >= 12.0 && best.is_none_or(|(best_g, _)| gutter > best_g) {
                best = Some((gutter, (left_max + right_min) * 0.5));
            }
        }
    }
    best.map(|(_, mid)| mid)
}

fn compare_line_top(
    a: Option<VisualRect>,
    b: Option<VisualRect>,
    idx_a: usize,
    idx_b: usize,
) -> std::cmp::Ordering {
    let key = |visual: Option<VisualRect>| match visual {
        Some(v) if v.top.is_finite() => (0u8, v.top),
        _ => (1u8, 0.0f32),
    };
    let (ka, ta) = key(a);
    let (kb, tb) = key(b);
    ka.cmp(&kb)
        .then_with(|| ta.total_cmp(&tb))
        .then_with(|| idx_a.cmp(&idx_b))
}

fn apply_permutation(lines: &mut [SourceLine], order: &[usize]) {
    let mut pos: Vec<usize> = vec![0; order.len()];
    for (target, &src) in order.iter().enumerate() {
        pos[src] = target;
    }
    let mut current: Vec<usize> = (0..lines.len()).collect();
    for i in 0..lines.len() {
        while current[i] != order[i] {
            let target_idx = pos[current[i]];
            lines.swap(i, target_idx);
            current.swap(i, target_idx);
        }
    }
}

fn median_line_leading(lines: &[SourceLine]) -> f32 {
    let mut leadings = Vec::new();
    for pair in lines.windows(2) {
        if let (Some(a), Some(b)) = (pair[0].visual, pair[1].visual) {
            let dy = b.top - a.top;
            if dy > 2.0 && dy < 80.0 {
                leadings.push(dy);
            }
        }
    }
    if leadings.is_empty() {
        return 14.0;
    }
    leadings.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    leadings[leadings.len() / 2]
}

fn should_insert_paragraph_break(
    prev: Option<VisualRect>,
    current: Option<VisualRect>,
    median_leading: f32,
    order: LayoutOrder,
) -> bool {
    if matches!(order, LayoutOrder::Uncertain(LayoutNotice::Vertical)) {
        return false;
    }
    let (Some(a), Some(b)) = (prev, current) else {
        return false;
    };
    let dy = b.top - a.top;
    // Column switch (jumps back toward top of page) or vertical gap clearly larger than leading.
    dy < -a.height().max(8.0) || dy > median_leading * 1.45
}

fn can_merge_anchor_rects(a: Rect, b: Rect, rotation: u32) -> bool {
    if rotation % 2 == 1 {
        // Rotated 90/270: same visual line shares unrotated X band.
        let overlap_x = (a.right.min(b.right) - a.left.max(b.left)).max(0.0);
        let min_w = (a.right - a.left).min(b.right - b.left).max(1.0);
        let gap_y = (b.bottom - a.top).max(a.bottom - b.top);
        overlap_x >= min_w * 0.4 && gap_y <= min_w * 2.5
    } else {
        // 0/180: same visual line shares unrotated Y band.
        let overlap_y = (a.top.min(b.top) - a.bottom.max(b.bottom)).max(0.0);
        let min_h = (a.top - a.bottom).min(b.top - b.bottom).max(1.0);
        let gap_x = (b.left - a.right).max(a.left - b.right);
        overlap_y >= min_h * 0.4 && gap_x <= min_h * 2.5
    }
}

fn coalesce_rects(rects: &mut Vec<Rect>, max_rects: usize) {
    while rects.len() > max_rects && rects.len() >= 2 {
        let mut merged = Vec::with_capacity(rects.len().div_ceil(2));
        let mut iter = std::mem::take(rects).into_iter();
        while let Some(first) = iter.next() {
            if let Some(second) = iter.next() {
                merged.push(Rect {
                    left: first.left.min(second.left),
                    bottom: first.bottom.min(second.bottom),
                    right: first.right.max(second.right),
                    top: first.top.max(second.top),
                });
            } else {
                merged.push(first);
            }
        }
        *rects = merged;
    }
}

fn normalize_query(query: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut last_space = true;
    for ch in query.chars().take(MAX_QUERY_CHARS) {
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            last_space = false;
        }
    }
    if out.last() == Some(&' ') {
        out.pop();
    }
    out
}

struct MatchScratch {
    active: Vec<usize>,
    next: Vec<usize>,
    seen: Vec<u32>,
    stamp: u32,
}

impl MatchScratch {
    fn new(needle_len: usize) -> Self {
        Self {
            active: Vec::with_capacity(needle_len + 1),
            next: Vec::with_capacity(needle_len + 1),
            seen: vec![0; needle_len + 1],
            stamp: 0,
        }
    }

    fn begin_step(&mut self) -> u32 {
        self.next.clear();
        if self.stamp == u32::MAX {
            self.seen.fill(0);
            self.stamp = 1;
        } else {
            self.stamp += 1;
        }
        self.stamp
    }
}

/// Bounded matcher over optional `LineEndHyphen` markers starting at `start`.
/// Avoids exponential spelling expansion by tracking reachable query indices at each unit.
fn match_from(
    units: &[FittedUnit],
    start: usize,
    needle: &[char],
    scratch: &mut MatchScratch,
) -> Option<usize> {
    let m = needle.len();
    scratch.active.clear();
    scratch.active.push(0);
    let max_span = m.saturating_mul(4).saturating_add(32);
    let limit = (start + max_span).min(units.len());

    let mut i = start;
    while i < limit && !scratch.active.is_empty() {
        let stamp = scratch.begin_step();
        let unit = units[i];
        let is_ws = unit.ch.is_whitespace() || unit.kind == UnitKind::LineBreak;

        if unit.kind == UnitKind::LineEndHyphen {
            for &j in &scratch.active {
                if j < m && needle[j] == '-' {
                    push_marked(&mut scratch.next, &mut scratch.seen, stamp, j + 1);
                }
                if j > 0 {
                    push_marked(&mut scratch.next, &mut scratch.seen, stamp, j);
                }
            }
        } else if is_ws {
            let cjk_join = unit.kind == UnitKind::LineBreak
                && i > start
                && i + 1 < units.len()
                && is_cjk(units[i - 1].ch)
                && is_cjk(units[i + 1].ch);
            for &j in &scratch.active {
                if j < m && needle[j] == ' ' {
                    push_marked(&mut scratch.next, &mut scratch.seen, stamp, j + 1);
                }
                if j > 0 && needle[j - 1] == ' ' {
                    push_marked(&mut scratch.next, &mut scratch.seen, stamp, j);
                }
                if cjk_join && j > 0 {
                    push_marked(&mut scratch.next, &mut scratch.seen, stamp, j);
                }
            }
        } else {
            let mut folded = ['\0'; 4];
            let mut folded_len = 0;
            for lc in unit.ch.to_lowercase() {
                if folded_len < folded.len() {
                    folded[folded_len] = lc;
                    folded_len += 1;
                }
            }
            for &j in &scratch.active {
                if j + folded_len <= m && needle[j..j + folded_len] == folded[..folded_len] {
                    push_marked(&mut scratch.next, &mut scratch.seen, stamp, j + folded_len);
                }
            }
        }

        i += 1;
        if scratch.seen[m] == stamp {
            return Some(i);
        }
        std::mem::swap(&mut scratch.active, &mut scratch.next);
    }
    None
}

fn push_marked(vec: &mut Vec<usize>, seen: &mut [u32], stamp: u32, value: usize) {
    if seen[value] != stamp {
        seen[value] = stamp;
        vec.push(value);
    }
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3000..=0x303F | 0xFF00..=0xFFEF
    )
}

fn make_snippet(units: &[FittedUnit], start: usize, end: usize) -> String {
    const CONTEXT: usize = 24;
    let lo = start.saturating_sub(CONTEXT);
    let hi = (end + CONTEXT).min(units.len());
    let mut out = String::new();
    if lo > 0 {
        out.push('…');
    }
    let mut prev_space = false;
    for unit in &units[lo..hi] {
        let ch = if unit.kind == UnitKind::LineBreak || unit.ch.is_whitespace() {
            ' '
        } else {
            unit.ch
        };
        if ch == ' ' {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if hi < units.len() {
        out.push('…');
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_column_layer() -> PageTextLayer {
        let crop = Rect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 800.0,
        };
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop,
            rotation: 0,
            label: Some("1".into()),
            images: false,
            other_content: true,
        };
        let mut glyphs = Vec::new();
        let mut offset = 0u32;
        let mut push_line = |text: &str, x0: f32, y0: f32, newline: bool| {
            for (i, ch) in text.chars().enumerate() {
                let left = x0 + (i as f32) * 8.0;
                glyphs.push(Glyph {
                    offset,
                    value: ch,
                    bounds: Some(Rect {
                        left,
                        bottom: y0,
                        right: left + 7.0,
                        top: y0 + 12.0,
                    }),
                    generated: false,
                });
                offset += 1;
            }
            if newline {
                glyphs.push(Glyph {
                    offset,
                    value: '\n',
                    bounds: None,
                    generated: true,
                });
                offset += 1;
            }
        };
        // Native order: L1, R1, L2, R2.
        push_line("Left one.", 50.0, 700.0, true);
        push_line("Right one.", 350.0, 700.0, true);
        push_line("Left two.", 50.0, 680.0, true);
        push_line("Right two.", 350.0, 680.0, false);
        PageTextLayer::from_page(&facts, glyphs)
    }

    #[test]
    fn two_column_source_spans_unit_bounds_and_search_exclude_right_column() {
        let layer = two_column_layer();
        let fitted = FittedText::project(&layer);
        assert_eq!(fitted.order, LayoutOrder::Confident);
        assert_eq!(
            fitted.text,
            "Left one.\nLeft two.\n\nRight one.\nRight two."
        );

        let l1_l2_len = "Left one.\nLeft two.".chars().count();
        assert_eq!(fitted.copy_span(0, l1_l2_len), "Left one.\nLeft two.");

        let spans = fitted.source_spans(0, l1_l2_len);
        assert_eq!(spans, vec![(0, 8), (21, 29)]);
        assert_eq!(
            fitted.fitted_span_for_source_spans(&spans),
            Some((0, l1_l2_len))
        );
        assert_eq!(
            fitted.fitted_ranges_for_source_spans(&spans),
            vec![(0, l1_l2_len)]
        );

        let bounds: Vec<Rect> = fitted.unit_bounds(&layer, 0, l1_l2_len).collect();
        assert!(!bounds.is_empty());
        assert!(bounds.iter().all(|r| r.right < 200.0));

        let hits = fitted.search("one. Left", 10);
        assert_eq!(hits.len(), 1);
        let hit_bounds: Vec<Rect> = fitted
            .unit_bounds(&layer, hits[0].fitted_start, hits[0].fitted_end)
            .collect();
        assert!(!hit_bounds.is_empty());
        assert!(hit_bounds.iter().all(|r| r.right < 200.0));
    }

    #[test]
    fn single_column_contiguous_source_spans_stays_single_span() {
        let crop = Rect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 800.0,
        };
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop,
            rotation: 0,
            label: None,
            images: false,
            other_content: true,
        };
        let mut glyphs = Vec::new();
        let mut offset = 0u32;
        for (line_idx, text) in ["First line.", "Second line."].iter().enumerate() {
            let y0 = 700.0 - (line_idx as f32) * 20.0;
            for (i, ch) in text.chars().enumerate() {
                let left = 50.0 + (i as f32) * 8.0;
                glyphs.push(Glyph {
                    offset,
                    value: ch,
                    bounds: Some(Rect {
                        left,
                        bottom: y0,
                        right: left + 7.0,
                        top: y0 + 12.0,
                    }),
                    generated: false,
                });
                offset += 1;
            }
            if line_idx == 0 {
                glyphs.push(Glyph {
                    offset,
                    value: '\n',
                    bounds: None,
                    generated: true,
                });
                offset += 1;
            }
        }
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        let spans = fitted.source_spans(0, fitted.units.len());
        assert_eq!(spans.len(), 1);
        assert_eq!(Some(spans[0]), fitted.source_span(0, fitted.units.len()));
    }

    #[test]
    fn rc36_cr249_077() {
        let crop = Rect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 800.0,
        };
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop,
            rotation: 0,
            label: None,
            images: false,
            other_content: true,
        };
        let mut glyphs = Vec::with_capacity(20_000);
        for i in 0..20_000u32 {
            let col = (i % 80) as f32;
            let row = (i / 80) as f32;
            glyphs.push(Glyph {
                offset: i,
                value: if i % 2 == 0 { 'a' } else { 'b' },
                bounds: Some(Rect {
                    left: 20.0 + col * 6.0,
                    bottom: 780.0 - row * 3.0,
                    right: 25.0 + col * 6.0,
                    top: 782.0 - row * 3.0,
                }),
                generated: false,
            });
        }
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        let started = std::time::Instant::now();
        let hits = fitted.search("a", MAX_SEARCH_HITS);
        assert_eq!(hits.len(), MAX_SEARCH_HITS);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        let two_col = FittedText::project(&two_column_layer());
        let l1_l2_len = "Left one.\nLeft two.".chars().count();
        assert_eq!(two_col.source_spans(0, l1_l2_len), vec![(0, 8), (21, 29)]);
    }

    #[test]
    fn rc36_cr249_013() {
        let crop = Rect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 800.0,
        };
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop,
            rotation: 0,
            label: None,
            images: false,
            other_content: true,
        };
        let mut glyphs = Vec::new();
        let mut offset = 0u32;
        let mut push_line = |text: &str, x0: f32, y0: f32, newline: bool| {
            for (i, ch) in text.chars().enumerate() {
                let left = x0 + (i as f32) * 8.0;
                glyphs.push(Glyph {
                    offset,
                    value: ch,
                    bounds: (!ch.is_whitespace()).then_some(Rect {
                        left,
                        bottom: y0,
                        right: left + 7.0,
                        top: y0 + 12.0,
                    }),
                    generated: ch.is_whitespace(),
                });
                offset += 1;
            }
            if newline {
                glyphs.push(Glyph {
                    offset,
                    value: '\n',
                    bounds: None,
                    generated: true,
                });
                offset += 1;
            }
        };
        push_line("Left lower", 50.0, 708.0, true);
        push_line("   ", 50.0, 740.0, true);
        push_line("Left upper", 50.0, 778.0, true);
        push_line("Right upper", 350.0, 778.0, true);
        push_line("Right lower", 350.0, 708.0, false);

        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        assert_eq!(fitted.order, LayoutOrder::Confident);
        let upper_pos = fitted.text.find("Left upper").unwrap();
        let lower_pos = fitted.text.find("Left lower").unwrap();
        let right_pos = fitted.text.find("Right upper").unwrap();
        assert!(upper_pos < lower_pos);
        assert!(lower_pos < right_pos);
    }

    #[test]
    fn rc36_cr249_014() {
        let crop = Rect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 800.0,
        };
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop,
            rotation: 0,
            label: None,
            images: false,
            other_content: true,
        };
        let mut glyphs = Vec::new();
        for i in 0..4000u32 {
            let ch = if i % 2 == 0 { 'a' } else { '\u{2}' };
            glyphs.push(Glyph {
                offset: i,
                value: ch,
                bounds: Some(Rect {
                    left: 20.0 + (i % 60) as f32 * 6.0,
                    bottom: 700.0 - (i / 60) as f32 * 10.0,
                    right: 25.0 + (i % 60) as f32 * 6.0,
                    top: 708.0 - (i / 60) as f32 * 10.0,
                }),
                generated: false,
            });
        }
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        let query = format!("{}z", "a-".repeat(120));
        let started = std::time::Instant::now();
        let hits = fitted.search(&query, 10);
        assert!(hits.is_empty());
        assert!(started.elapsed() < std::time::Duration::from_secs(1));

        let polls = std::cell::Cell::new(0usize);
        let (cancelled_hits, completed) = fitted.search_with_cancel("a", MAX_SEARCH_HITS, || {
            let n = polls.get();
            polls.set(n + 1);
            n >= 3
        });
        assert!(!completed);
        assert!(cancelled_hits.len() < 5);
    }
}
