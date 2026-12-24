//! Reader-side fitted text cache, wrapping, streaming search state, and single-page selection.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use grimoire_core::unicode_width::UnicodeWidthChar;
use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::pdf_reader::{
    AnchorGeometry, Error, FittedText, FittedUnit, Glyph, LayoutOrder, MAX_SEARCH_HITS, PageFacts,
    PageTextLayer, UnitKind,
};
use crate::theme::Theme;

use super::worker::message;

pub(super) const MAX_RETAINED_BYTES: usize = 16 * 1024 * 1024;
const MAX_CACHED_PAGES: usize = 2;

#[derive(Clone, Debug)]
pub(super) struct WrappedLine {
    pub start: usize,
    pub end: usize,
}

pub(super) struct CachedPage {
    pub index: u32,
    pub label: Option<String>,
    pub facts: Option<PageFacts>,
    pub layer: PageTextLayer,
    pub fitted: FittedText,
    pub notice: &'static str,
    wrapped_width: u16,
    lines: Vec<WrappedLine>,
}

impl CachedPage {
    pub fn mapped(&self) -> Option<super::capture::MappedPage> {
        Some(super::capture::MappedPage::from_fitted(
            self.facts.as_ref()?,
            &self.layer,
            &self.fitted,
        ))
    }
    pub fn from_result(index: u32, facts: PageFacts, text: Result<Vec<Glyph>, Error>) -> Self {
        let label = facts.label.clone();
        let (layer, fitted, notice) = match text {
            Ok(glyphs) => {
                let layer = PageTextLayer::from_page(&facts, glyphs);
                let fitted = FittedText::project(&layer);
                let notice = if fitted.is_usable() {
                    match fitted.order {
                        LayoutOrder::Uncertain(reason) => reason.message(),
                        LayoutOrder::Confident if facts.images => {
                            "Fitted text · This page also contains images."
                        }
                        LayoutOrder::Confident => "Fitted text",
                    }
                } else if facts.images && !facts.other_content {
                    "This appears to be an image-only page."
                } else if !facts.images && !facts.other_content {
                    "Blank page."
                } else {
                    "No usable text on this page."
                };
                (layer, fitted, notice)
            }
            Err(error) => {
                let layer = PageTextLayer::from_page(&facts, Vec::new());
                let fitted = FittedText::project(&layer);
                (layer, fitted, message(error))
            }
        };
        Self {
            index,
            facts: Some(facts),
            label,
            layer,
            fitted,
            notice,
            wrapped_width: 0,
            lines: Vec::new(),
        }
    }

    pub fn from_error(index: u32, error: Error) -> Self {
        let empty_rect = crate::pdf_reader::Rect {
            left: 0.0,
            bottom: 0.0,
            right: 1.0,
            top: 1.0,
        };
        let layer = PageTextLayer {
            version: crate::pdf_reader::TEXT_LAYER_VERSION,
            crop: empty_rect,
            width: 1.0,
            rotation: 0,
            glyphs: Vec::new(),
        };
        let fitted = FittedText::project(&layer);
        Self {
            index,
            facts: None,
            label: None,
            layer,
            fitted,
            notice: message(error),
            wrapped_width: 0,
            lines: Vec::new(),
        }
    }

    pub fn ensure_wrapped(&mut self, width: u16) -> &[WrappedLine] {
        let width = width.max(1);
        if self.wrapped_width != width {
            self.lines = wrap_units(&self.fitted.units, width);
            self.wrapped_width = width;
        }
        &self.lines
    }

    pub fn wrapped_lines(&self) -> &[WrappedLine] {
        &self.lines
    }

    pub fn approx_bytes(&self) -> usize {
        self.layer.approx_bytes()
            + self.fitted.approx_bytes()
            + self.lines.len() * std::mem::size_of::<WrappedLine>()
            + self.label.as_ref().map_or(0, String::capacity)
    }

    pub fn row_for_unit(&self, unit_idx: usize) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        for (row, line) in self.lines.iter().enumerate() {
            if unit_idx >= line.start && unit_idx < line.end {
                return row;
            }
            if unit_idx == line.end
                && self
                    .lines
                    .get(row + 1)
                    .is_none_or(|next| next.start > line.end)
            {
                return row;
            }
            if unit_idx < line.start {
                return row.saturating_sub(1);
            }
        }
        self.lines.len().saturating_sub(1)
    }

    pub fn col_for_unit(&self, row: usize, unit_idx: usize) -> usize {
        let Some(line) = self.lines.get(row) else {
            return 0;
        };
        let end = unit_idx.min(line.end);
        let mut col = 0;
        for unit in &self.fitted.units[line.start..end] {
            col += char_cells(unit.ch);
        }
        col
    }

    pub fn unit_for_row_col(&self, row: usize, target_col: usize) -> usize {
        let Some(line) = self.lines.get(row) else {
            return self.fitted.units.len();
        };
        let mut col = 0;
        for (idx, unit) in self
            .fitted
            .units
            .iter()
            .enumerate()
            .take(line.end)
            .skip(line.start)
        {
            let w = char_cells(unit.ch);
            if col + w > target_col {
                return idx;
            }
            col += w;
        }
        let soft_wrapped = self
            .lines
            .get(row + 1)
            .is_some_and(|next| next.start == line.end);
        if soft_wrapped && line.end > line.start {
            line.end - 1
        } else {
            line.end
        }
    }
}

/// Bounded cache holding at most the current page and one adjacent page within 16 MiB.
#[derive(Default)]
pub(super) struct PageCache {
    pages: Vec<CachedPage>,
}

impl PageCache {
    pub fn get(&self, index: u32) -> Option<&CachedPage> {
        self.pages.iter().find(|page| page.index == index)
    }

    pub fn get_mut(&mut self, index: u32) -> Option<&mut CachedPage> {
        self.pages.iter_mut().find(|page| page.index == index)
    }

    pub fn insert(&mut self, page: CachedPage, current: u32, search_bytes: usize) {
        self.pages.retain(|existing| existing.index != page.index);
        self.pages.push(page);
        self.enforce_budget(current, search_bytes);
    }

    pub fn enforce_budget(&mut self, current: u32, search_bytes: usize) {
        // Keep only the current page and adjacent pages (distance <= 1).
        self.pages
            .retain(|page| page.index == current || page.index.abs_diff(current) == 1);
        // Never keep more than current + one adjacent page.
        while self.pages.len() > MAX_CACHED_PAGES {
            if let Some(pos) = self.pages.iter().position(|page| page.index != current) {
                self.pages.remove(pos);
            } else {
                self.pages.remove(0);
            }
        }
        // Respect the 16 MiB combined retained budget, evicting the adjacent page first.
        while self.total_bytes() + search_bytes > MAX_RETAINED_BYTES && self.pages.len() > 1 {
            if let Some(pos) = self.pages.iter().position(|page| page.index != current) {
                self.pages.remove(pos);
            } else {
                break;
            }
        }
    }

    pub fn total_bytes(&self) -> usize {
        self.pages.iter().map(CachedPage::approx_bytes).sum()
    }

    #[cfg(test)]
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.pages.len()
    }

    #[cfg(test)]
    #[cfg(test)]
    pub fn evict_non_current(&mut self, current: u32) {
        self.pages.retain(|page| page.index == current);
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        self.pages.clear();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchHit {
    pub page: u32,
    pub label: Option<String>,
    pub fitted_start: usize,
    pub fitted_end: usize,
    pub source_start: u32,
    pub source_end: u32,
    pub snippet: String,
}

impl SearchHit {
    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.snippet.capacity()
            + self.label.as_ref().map_or(0, String::capacity)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum SearchStatus {
    #[default]
    Idle,
    Running,
    Finished,
    Cancelled,
    TimedOut,
    Capped,
}

#[derive(Default)]
pub(super) struct SearchState {
    pub id: u64,
    pub query: String,
    pub hits: Vec<SearchHit>,
    pub current: Option<usize>,
    pub running: Option<Arc<AtomicBool>>,
    pub status: SearchStatus,
    pub skipped_no_text: u32,
    pub failed_pages: u32,
    pub active_highlight: Option<(u32, usize, usize)>,
}

impl SearchState {
    pub fn start(&mut self, query: String, cancel: Arc<AtomicBool>) -> u64 {
        self.cancel();
        self.id = self.id.wrapping_add(1).max(1);
        self.query = query;
        self.hits.clear();
        self.current = None;
        self.running = Some(cancel);
        self.status = SearchStatus::Running;
        self.skipped_no_text = 0;
        self.failed_pages = 0;
        self.active_highlight = None;
        self.id
    }

    pub fn cancel(&mut self) {
        if let Some(flag) = self.running.take() {
            flag.store(true, Ordering::Relaxed);
            if self.status == SearchStatus::Running {
                self.status = SearchStatus::Cancelled;
            }
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn approx_bytes(&self) -> usize {
        self.query.capacity() + self.hits.iter().map(SearchHit::approx_bytes).sum::<usize>()
    }

    pub fn summary_line(&self) -> String {
        let count = self.hits.len();
        let plural = if count == 1 { "match" } else { "matches" };
        let base = match self.status {
            SearchStatus::Idle => "Type a phrase and press Enter to search.".into(),
            SearchStatus::Running => format!("Searching… {count} {plural} so far"),
            SearchStatus::Finished if count == 0 => "No matches found.".into(),
            SearchStatus::Finished => format!("{count} {plural}"),
            SearchStatus::Cancelled => format!("Search cancelled · {count} {plural} found"),
            SearchStatus::TimedOut => format!("Search timed out · {count} {plural} found"),
            SearchStatus::Capped => {
                format!("Showing first {MAX_SEARCH_HITS} matches (limit reached)")
            }
        };
        let mut out = base;
        if self.skipped_no_text > 0 {
            let p = if self.skipped_no_text == 1 {
                "page"
            } else {
                "pages"
            };
            out.push_str(&format!(
                " · {} {p} without usable text skipped",
                self.skipped_no_text
            ));
        }
        if self.failed_pages > 0 {
            let p = if self.failed_pages == 1 {
                "page"
            } else {
                "pages"
            };
            out.push_str(&format!(" · {} {p} could not be read", self.failed_pages));
        }
        out
    }

    pub fn row_label(&self, index: usize, page_count: u32) -> Option<String> {
        let hit = self.hits.get(index)?;
        let loc = match &hit.label {
            Some(label) => format!("File page {} of {page_count} (label {label})", hit.page + 1),
            None => format!("File page {} of {page_count}", hit.page + 1),
        };
        Some(format!("{loc} · {}", hit.snippet))
    }
}

/// Single-page keyboard caret and text selection state.
#[derive(Clone, Debug)]
pub(super) struct SelectionState {
    pub page: u32,
    pub caret: usize,
    pub anchor: Option<usize>,
    pub source_span: Option<(u32, u32)>,
    pub source_spans: Vec<(u32, u32)>,
    pub cached_copy: Option<String>,
    pub cached_anchor: Option<AnchorGeometry>,
    pub boundary_hit: bool,
    /// When `End` lands on a soft-wrap boundary shared with the next row's
    /// `start`, remember the row that owns the trailing caret so `Home` and
    /// rendering stay on that row instead of jumping to the next row.
    pub eol_row: Option<usize>,
    /// Native source offsets (anchor, focus) of a pointer drag in Original
    /// view. The fitted selection can split into several source spans, so the
    /// next pointer event continues from these instead of `source_span`.
    /// Any keyboard edit or refresh of the fitted range clears it.
    pub pointer_drag: Option<(u32, u32)>,
}

impl SelectionState {
    pub fn enter(page: &CachedPage, top_row: usize) -> Option<Self> {
        if !page.fitted.is_usable() || page.fitted.units.is_empty() {
            return None;
        }
        let caret = page
            .wrapped_lines()
            .get(top_row)
            .map_or(0, |line| line.start)
            .min(page.fitted.units.len().saturating_sub(1));
        Some(Self {
            page: page.index,
            caret,
            anchor: None,
            source_span: None,
            source_spans: Vec::new(),
            cached_copy: None,
            cached_anchor: None,
            boundary_hit: false,
            eol_row: None,
            pointer_drag: None,
        })
    }

    pub fn caret_row(&self, page: &CachedPage) -> usize {
        let len = page.fitted.units.len();
        let caret = self.caret.min(len);
        if let Some(row) = self.eol_row
            && page
                .wrapped_lines()
                .get(row)
                .is_some_and(|l| l.end == caret)
        {
            return row;
        }
        page.row_for_unit(caret)
    }

    pub fn range(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        let lo = anchor.min(self.caret);
        let hi = anchor.max(self.caret);
        (lo < hi).then_some((lo, hi))
    }

    pub fn move_caret(&mut self, page: &CachedPage, key: KeyCode, shift: bool) -> bool {
        let len = page.fitted.units.len();
        if len == 0 || page.index != self.page {
            return false;
        }
        self.boundary_hit = false;
        let old_caret = self.caret.min(len);
        let mut next_eol_row = None;
        let new_caret = match key {
            KeyCode::Left => {
                if old_caret == 0 {
                    if shift {
                        self.boundary_hit = true;
                    }
                    0
                } else {
                    old_caret - 1
                }
            }
            KeyCode::Right => {
                if old_caret >= len {
                    if shift {
                        self.boundary_hit = true;
                    }
                    len
                } else {
                    old_caret + 1
                }
            }
            KeyCode::Up => {
                let row = self.caret_row(page);
                if row == 0 {
                    if shift {
                        self.boundary_hit = true;
                    }
                    0
                } else {
                    let col = page.col_for_unit(row, old_caret);
                    page.unit_for_row_col(row - 1, col)
                }
            }
            KeyCode::Down => {
                let row = self.caret_row(page);
                let last_row = page.wrapped_lines().len().saturating_sub(1);
                if row >= last_row {
                    if shift {
                        self.boundary_hit = true;
                    }
                    len
                } else {
                    let col = page.col_for_unit(row, old_caret);
                    page.unit_for_row_col(row + 1, col)
                }
            }
            KeyCode::Home => {
                let row = self.caret_row(page);
                page.wrapped_lines().get(row).map_or(0, |l| l.start)
            }
            KeyCode::End => {
                let row = self.caret_row(page);
                next_eol_row = Some(row);
                page.wrapped_lines().get(row).map_or(len, |l| l.end)
            }
            _ => return false,
        };

        if shift {
            self.anchor.get_or_insert(old_caret);
        } else {
            self.anchor = None;
        }
        self.caret = new_caret;
        self.eol_row = next_eol_row;
        self.refresh_cached(page);
        true
    }

    pub fn refresh_cached(&mut self, page: &CachedPage) {
        if page.index != self.page {
            return;
        }
        self.pointer_drag = None;
        if let Some((lo, hi)) = self.range() {
            self.source_spans = page.fitted.source_spans(lo, hi);
            self.source_span = (self.source_spans.len() == 1).then(|| self.source_spans[0]);
            self.cached_copy = Some(page.fitted.copy_span(lo, hi));
            self.cached_anchor = page.fitted.anchor_geometry(&page.layer, lo, hi);
        } else {
            self.source_spans.clear();
            self.source_span = None;
            self.cached_copy = None;
            self.cached_anchor = None;
        }
    }

    /// Restore fitted indices from canonical source offsets after page eviction and reload.
    pub fn rehydrate(&mut self, page: &CachedPage) {
        if page.index != self.page {
            return;
        }
        let spans = if !self.source_spans.is_empty() {
            self.source_spans.as_slice()
        } else if let Some(ref span) = self.source_span {
            std::slice::from_ref(span)
        } else {
            &[]
        };
        if !spans.is_empty()
            && let Some((lo, hi)) = page.fitted.fitted_span_for_source_spans(spans)
        {
            let reversed = self.anchor.is_some_and(|a| a > self.caret);
            if reversed {
                self.anchor = Some(hi);
                self.caret = lo;
            } else {
                self.anchor = Some(lo);
                self.caret = hi;
            }
            self.refresh_cached(page);
        } else {
            let len = page.fitted.units.len();
            self.caret = self.caret.min(len);
            self.anchor = self.anchor.map(|a| a.min(len));
        }
    }

    pub fn copy_text(&self, page: Option<&CachedPage>) -> Option<String> {
        if let Some(page) = page
            && page.index == self.page
            && let Some((lo, hi)) = self.range()
        {
            return Some(page.fitted.copy_span(lo, hi));
        }
        self.cached_copy.clone()
    }
}

pub(super) fn render_page_lines(
    page: &CachedPage,
    selection: Option<&SelectionState>,
    highlight: Option<(u32, usize, usize)>,
    marks: &[(usize, usize)],
    theme: &Theme,
) -> Vec<Line<'static>> {
    let base = Style::default().fg(theme.text);
    let sel_style = Style::default().fg(theme.text).bg(theme.sel);
    let hit_style = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::REVERSED);
    let caret_style = Style::default()
        .fg(theme.text)
        .add_modifier(Modifier::REVERSED);

    let sel_range = selection
        .filter(|s| s.page == page.index)
        .and_then(SelectionState::range);
    let caret_pos = selection
        .filter(|s| s.page == page.index && s.range().is_none())
        .map(|s| s.caret);
    let caret_row = selection
        .filter(|s| s.page == page.index && s.range().is_none())
        .map(|s| s.caret_row(page));
    let hit_range = highlight
        .filter(|(p, _, _)| *p == page.index)
        .map(|(_, lo, hi)| (lo, hi));

    let mut out = Vec::with_capacity(page.wrapped_lines().len());
    for (row, line) in page.wrapped_lines().iter().enumerate() {
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut current_style = base;
        let mut buf = String::new();
        let trailing_caret = caret_pos == Some(line.end) && caret_row == Some(row);
        let line_width: usize = page
            .fitted
            .units
            .get(line.start..line.end)
            .unwrap_or_default()
            .iter()
            .map(|u| char_cells(u.ch))
            .sum();
        let full_width_trailing_caret = trailing_caret
            && line.end > line.start
            && line_width >= usize::from(page.wrapped_width);

        for (idx, unit) in page
            .fitted
            .units
            .iter()
            .enumerate()
            .take(line.end)
            .skip(line.start)
        {
            let ch = unit.ch;
            let style = if sel_range.is_some_and(|(lo, hi)| idx >= lo && idx < hi) {
                sel_style
            } else if hit_range.is_some_and(|(lo, hi)| idx >= lo && idx < hi) {
                hit_style
            } else if full_width_trailing_caret && idx + 1 == line.end {
                // End on a full-width row has nowhere else to draw, so it
                // wins over a saved highlight on that last cell.
                caret_style
            } else if marks.iter().any(|&(a, b)| idx >= a && idx < b) {
                base.fg(theme.accent)
            } else if caret_pos == Some(idx) && caret_row == Some(row) {
                caret_style
            } else {
                base
            };
            if style != current_style {
                if !buf.is_empty() {
                    spans.push(Span::styled(std::mem::take(&mut buf), current_style));
                }
                current_style = style;
            }
            buf.push(ch);
        }
        if !buf.is_empty() {
            spans.push(Span::styled(buf, current_style));
        }
        if trailing_caret && !full_width_trailing_caret {
            spans.push(Span::styled(" ", caret_style));
        }
        out.push(Line::from(spans));
    }
    out
}

fn char_cells(ch: char) -> usize {
    UnicodeWidthChar::width(ch).unwrap_or(0).max(1)
}

fn wrap_units(units: &[FittedUnit], width: u16) -> Vec<WrappedLine> {
    let max_cols = usize::from(width).max(1);
    let mut lines = Vec::new();
    let mut i = 0;

    while i < units.len() {
        if units[i].kind == UnitKind::LineBreak {
            lines.push(WrappedLine { start: i, end: i });
            i += 1;
            continue;
        }
        // Find end of logical line (up to next LineBreak or EOF).
        let mut line_end = i;
        while line_end < units.len() && units[line_end].kind != UnitKind::LineBreak {
            line_end += 1;
        }

        let mut seg_start = i;
        while seg_start < line_end {
            let mut cols = 0usize;
            let mut idx = seg_start;
            let mut last_break: Option<usize> = None;

            while idx < line_end {
                let w = char_cells(units[idx].ch);
                if cols + w > max_cols {
                    break;
                }
                cols += w;
                idx += 1;
                if units[idx - 1].ch.is_whitespace() {
                    last_break = Some(idx);
                }
            }

            if idx == seg_start {
                // Single wide character wider than max_cols (e.g. width == 1): emit 1 char.
                lines.push(WrappedLine {
                    start: seg_start,
                    end: seg_start + 1,
                });
                seg_start += 1;
            } else if idx < line_end
                && let Some(brk) = last_break
                && brk > seg_start
            {
                lines.push(WrappedLine {
                    start: seg_start,
                    end: brk,
                });
                seg_start = brk;
            } else {
                lines.push(WrappedLine {
                    start: seg_start,
                    end: idx,
                });
                seg_start = idx;
            }
        }

        // Advance past the terminating LineBreak (if any).
        i = if line_end < units.len() {
            line_end + 1
        } else {
            line_end
        };
    }

    if lines.is_empty() {
        lines.push(WrappedLine { start: 0, end: 0 });
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf_reader::Rect;

    fn two_column_page() -> CachedPage {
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

        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        page.ensure_wrapped(80);
        page
    }

    #[test]
    fn two_column_rehydrate_keeps_left_column_selection_without_right_column() {
        let page = two_column_page();
        assert_eq!(
            page.fitted.text,
            "Left one.\nLeft two.\n\nRight one.\nRight two."
        );
        let l1_l2_len = "Left one.\nLeft two.".chars().count();
        let mut sel = SelectionState::enter(&page, 0).expect("usable page");
        sel.anchor = Some(0);
        sel.caret = l1_l2_len;
        sel.refresh_cached(&page);
        assert_eq!(
            sel.copy_text(Some(&page)).as_deref(),
            Some("Left one.\nLeft two.")
        );

        // Rehydrating (as happens when entering the current page number) must not pull in R1.
        sel.rehydrate(&page);
        assert_eq!(
            sel.copy_text(Some(&page)).as_deref(),
            Some("Left one.\nLeft two.")
        );
    }

    #[test]
    fn single_column_contiguous_selection_works_as_before() {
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
        for (line_idx, text) in ["Line one.", "Line two."].iter().enumerate() {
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
        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        page.ensure_wrapped(80);
        let mut sel = SelectionState::enter(&page, 0).expect("usable page");
        sel.anchor = Some(0);
        sel.caret = page.fitted.units.len();
        sel.refresh_cached(&page);
        assert_eq!(sel.source_span, Some((0, 18)));
        assert_eq!(sel.source_spans, vec![(0, 18)]);
        assert_eq!(
            sel.copy_text(Some(&page)).as_deref(),
            Some("Line one.\nLine two.")
        );

        sel.rehydrate(&page);
        assert_eq!(sel.source_span, Some((0, 18)));
        assert_eq!(
            sel.copy_text(Some(&page)).as_deref(),
            Some("Line one.\nLine two.")
        );
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn rc36_cr249_037() {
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
        let text = "alpha beta gamma";
        let glyphs: Vec<Glyph> = text
            .chars()
            .enumerate()
            .map(|(i, ch)| Glyph {
                offset: u32::try_from(i).unwrap(),
                value: ch,
                bounds: Some(Rect {
                    left: 20.0 + i as f32 * 8.0,
                    bottom: 700.0,
                    right: 27.0 + i as f32 * 8.0,
                    top: 712.0,
                }),
                generated: false,
            })
            .collect();
        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        page.ensure_wrapped(10); // soft-wraps after "alpha " or "beta "
        assert!(page.wrapped_lines().len() >= 2);
        let row1_start = page.wrapped_lines()[1].start;
        assert_eq!(page.wrapped_lines()[0].end, row1_start);
        assert_eq!(page.row_for_unit(row1_start), 1);

        let mut sel = SelectionState::enter(&page, 1).expect("usable");
        assert_eq!(sel.caret, row1_start);
        assert!(sel.move_caret(&page, KeyCode::Home, false));
        assert_eq!(sel.caret, row1_start);
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn rc36_cr249_038() {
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
        let glyphs: Vec<Glyph> = "hi"
            .chars()
            .enumerate()
            .map(|(i, ch)| Glyph {
                offset: u32::try_from(i).unwrap(),
                value: ch,
                bounds: Some(Rect {
                    left: 20.0 + i as f32 * 8.0,
                    bottom: 700.0,
                    right: 27.0 + i as f32 * 8.0,
                    top: 712.0,
                }),
                generated: false,
            })
            .collect();
        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        page.ensure_wrapped(20);
        let mut sel = SelectionState::enter(&page, 0).expect("usable");
        assert!(sel.move_caret(&page, KeyCode::End, false));
        assert_eq!(sel.caret, page.fitted.units.len());

        let theme = crate::theme::default_theme();
        let lines = render_page_lines(&page, Some(&sel), None, &[], &theme);
        assert_eq!(lines.len(), 1);
        let has_caret_cell = lines[0].spans.iter().any(|span| {
            span.content.as_ref() == " " && span.style.add_modifier.contains(Modifier::REVERSED)
        });
        assert!(
            has_caret_cell,
            "expected reversed caret cell at end of non-empty row: {:?}",
            lines[0].spans
        );
    }

    #[test]
    fn nrev_141_002_vertical_movement_across_short_soft_wrap_stays_on_destination_row() {
        let make_page = |lines: &[&str]| {
            let mut glyphs = Vec::new();
            let mut offset = 0u32;
            for (line_idx, text) in lines.iter().enumerate() {
                let y = 700.0 - (line_idx as f32) * 30.0;
                for (i, ch) in text.chars().enumerate() {
                    glyphs.push(Glyph {
                        offset,
                        value: ch,
                        generated: false,
                        bounds: Some(Rect {
                            left: 50.0 + (i as f32) * 7.0,
                            bottom: y,
                            right: 56.0 + (i as f32) * 7.0,
                            top: y + 12.0,
                        }),
                    });
                    offset += 1;
                }
                if line_idx + 1 < lines.len() {
                    glyphs.push(Glyph {
                        offset,
                        value: '\n',
                        generated: true,
                        bounds: None,
                    });
                    offset += 1;
                }
            }
            let facts = PageFacts {
                width: 612.0,
                height: 792.0,
                rotation: 0,
                crop: Rect {
                    left: 0.0,
                    bottom: 0.0,
                    right: 612.0,
                    top: 792.0,
                },
                images: false,
                other_content: false,
                label: None,
            };
            let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
            page.ensure_wrapped(10);
            page
        };

        // 1. "one abcdefghi" wrapped at width 10 -> row 0 "one " (soft wrap), row 1 "abcdefghi".
        let page = make_page(&["one abcdefghi"]);
        assert_eq!(page.wrapped_lines().len(), 2);
        let row1_col7 = page.unit_for_row_col(1, 7);
        assert_eq!(page.row_for_unit(row1_col7), 1);

        // Plain Up from col 7 of row 1 must move to row 0 (not stay at row 1's start).
        let mut sel = SelectionState::enter(&page, 1).expect("usable");
        sel.caret = row1_col7;
        sel.anchor = None;
        assert!(sel.move_caret(&page, KeyCode::Up, false));
        assert_eq!(page.row_for_unit(sel.caret), 0, "Up must move to row 0");
        assert!(sel.caret < page.wrapped_lines()[1].start);

        // Shift-Up from col 7 of row 1 must land on row 0 and extend selection to match caret.
        let mut sel = SelectionState::enter(&page, 1).expect("usable");
        sel.caret = row1_col7;
        sel.anchor = None;
        assert!(sel.move_caret(&page, KeyCode::Up, true));
        assert_eq!(
            page.row_for_unit(sel.caret),
            0,
            "Shift-Up must land on row 0"
        );
        assert_eq!(sel.range(), Some((sel.caret, row1_col7)));

        // Exclusive end on the final row is preserved.
        let final_end = page.unit_for_row_col(1, 50);
        assert_eq!(final_end, page.wrapped_lines()[1].end);
        assert_eq!(page.row_for_unit(final_end), 1);

        // 2. Down across an interior short soft-wrapped row must not skip that row.
        let page3 = make_page(&["012345678", "one abcdefghi"]);
        assert_eq!(page3.wrapped_lines().len(), 3);
        let row0_col7 = page3.unit_for_row_col(0, 7);
        assert_eq!(page3.row_for_unit(row0_col7), 0);
        // Exclusive end on hard-broken row 0 is preserved.
        let row0_end = page3.unit_for_row_col(0, 50);
        assert_eq!(row0_end, page3.wrapped_lines()[0].end);
        assert_eq!(page3.row_for_unit(row0_end), 0);

        let mut sel3 = SelectionState::enter(&page3, 0).expect("usable");
        sel3.caret = row0_col7;
        sel3.anchor = None;
        assert!(sel3.move_caret(&page3, KeyCode::Down, false));
        assert_eq!(
            page3.row_for_unit(sel3.caret),
            1,
            "Down must land on row 1, not skip to row 2"
        );
        assert!(sel3.move_caret(&page3, KeyCode::Down, false));
        assert_eq!(page3.row_for_unit(sel3.caret), 2);
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn nrev_141_008_end_on_full_width_final_row_renders_caret_inside_viewport() {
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
        let glyphs: Vec<Glyph> = "a abcde"
            .chars()
            .enumerate()
            .map(|(i, ch)| Glyph {
                offset: u32::try_from(i).unwrap(),
                value: ch,
                bounds: Some(Rect {
                    left: 20.0 + i as f32 * 8.0,
                    bottom: 700.0,
                    right: 27.0 + i as f32 * 8.0,
                    top: 712.0,
                }),
                generated: false,
            })
            .collect();
        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        page.ensure_wrapped(5);
        assert_eq!(page.wrapped_lines().len(), 2);

        // Move to End on the full-width final row ("abcde" at width 5).
        let mut sel = SelectionState::enter(&page, 1).expect("usable");
        assert!(sel.move_caret(&page, KeyCode::End, false));
        assert_eq!(sel.caret, page.fitted.units.len());

        // Render into a 5x2 TestBackend and verify a REVERSED caret cell is visible inside 0..5.
        let theme = crate::theme::default_theme();
        let lines = render_page_lines(&page, Some(&sel), None, &[], &theme);
        let backend = ratatui::backend::TestBackend::new(5, 2);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                f.render_widget(ratatui::widgets::Paragraph::new(lines), f.area());
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let has_visible_caret =
            (0..5u16).any(|x| buf[(x, 1)].modifier.contains(Modifier::REVERSED));
        assert!(
            has_visible_caret,
            "End on a full-width final row must render a visible caret cell inside the 5-col viewport"
        );
    }

    #[allow(clippy::cast_possible_truncation)] // small test fixtures
    #[test]
    fn cr261_4967620995_end_caret_on_full_width_row_shows_over_a_saved_highlight() {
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
        let glyphs: Vec<Glyph> = "a abcde"
            .chars()
            .enumerate()
            .map(|(i, ch)| Glyph {
                offset: u32::try_from(i).unwrap(),
                value: ch,
                bounds: Some(Rect {
                    left: 20.0 + i as f32 * 8.0,
                    bottom: 700.0,
                    right: 27.0 + i as f32 * 8.0,
                    top: 712.0,
                }),
                generated: false,
            })
            .collect();
        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        page.ensure_wrapped(5);
        assert_eq!(page.wrapped_lines().len(), 2);

        // Move to End on the full-width final row ("abcde" at width 5).
        let mut sel = SelectionState::enter(&page, 1).expect("usable");
        assert!(sel.move_caret(&page, KeyCode::End, false));
        assert_eq!(sel.caret, page.fitted.units.len());

        // Render into a 5x2 TestBackend and verify a REVERSED caret cell is visible inside 0..5.
        let theme = crate::theme::default_theme();
        // A saved highlight covers the whole page, the full-width row included.
        let marks = [(0, page.fitted.units.len())];
        let lines = render_page_lines(&page, Some(&sel), None, &marks, &theme);
        let backend = ratatui::backend::TestBackend::new(5, 2);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                f.render_widget(ratatui::widgets::Paragraph::new(lines), f.area());
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let has_visible_caret =
            (0..5u16).any(|x| buf[(x, 1)].modifier.contains(Modifier::REVERSED));
        assert!(
            has_visible_caret,
            "End on a full-width row under a saved highlight must still show its caret"
        );
    }

    #[test]
    fn cr258_4964284139_home_after_end_on_soft_wrap_returns_to_first_row_start() {
        let facts = PageFacts {
            width: 600.0,
            height: 800.0,
            crop: Rect {
                left: 0.0,
                bottom: 0.0,
                right: 600.0,
                top: 800.0,
            },
            rotation: 0,
            label: None,
            images: false,
            other_content: true,
        };
        let glyphs: Vec<Glyph> = "alpha beta gamma"
            .chars()
            .enumerate()
            .map(|(i, ch)| Glyph {
                offset: u32::try_from(i).unwrap(),
                value: ch,
                bounds: Some(Rect {
                    left: 20.0 + i as f32 * 8.0,
                    bottom: 700.0,
                    right: 27.0 + i as f32 * 8.0,
                    top: 712.0,
                }),
                generated: false,
            })
            .collect();
        let mut page = CachedPage::from_result(0, facts, Ok(glyphs));
        page.ensure_wrapped(10);
        // Row 0: "alpha " (0..6), Row 1: "beta " (6..11), Row 2: "gamma" (11..16).
        let mut sel = SelectionState::enter(&page, 0).expect("selection");
        assert!(sel.move_caret(&page, KeyCode::End, false));
        assert_eq!(sel.caret, 6, "End on row 0 should land at row 0 end (6)");
        assert!(sel.move_caret(&page, KeyCode::Home, false));
        assert_eq!(
            sel.caret, 0,
            "Home after End on a soft-wrapped first row must return to row 0 start (0)"
        );

        // Reaching offset 6 directly via Right from row 0 should belong to row 1.
        for _ in 0..6 {
            assert!(sel.move_caret(&page, KeyCode::Right, false));
        }
        assert_eq!(sel.caret, 6);
        assert!(sel.move_caret(&page, KeyCode::Home, false));
        assert_eq!(
            sel.caret, 6,
            "Home when caret reached row 1 col 0 directly must stay at row 1 start (6)"
        );
    }
}
