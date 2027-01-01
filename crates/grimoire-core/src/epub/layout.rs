//! Pure layout projection from a [`ChapterStream`] into display lines for a given cell width.
//!
//! No terminal, no Ratatui widgets, no filesystem access. Uses the same `unicode-width` 0.2.2
//! `UnicodeWidthStr::width` policy as `wros-graphics/src/unifont.rs` (`symbol.width().clamp(1, 2)`
//! for visible cells, `0` for zero-width control/format clusters) and resolves paragraph-level
//! and per-line bidirectional visual order with `unicode-bidi`.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use super::chapter::{
    Block, BlockKind, ChapterStream, Direction, FigureBlock, FixedLayoutKind, LinkTarget,
    NodeAnchor, Run, TableBlock, VerseLine,
};
use super::limits::{EpubError, LimitKind, MAX_LAYOUT_MEMORY_BYTES};

/// Maximum reading measure in terminal cells when the pane is wide enough.
pub const MAX_READING_MEASURE: usize = 76;

/// Default height in rows reserved for a figure box before image dimensions are probed.
pub const DEFAULT_FIGURE_BOX_HEIGHT: usize = 6;

/// Compute the reading measure in cells for a pane of `pane_width` cells.
///
/// Caps at [`MAX_READING_MEASURE`] (76 cells) when there is room, and uses the full
/// width at narrower panes (at least 1 cell).
pub fn reading_measure(pane_width: usize) -> usize {
    pane_width.clamp(1, MAX_READING_MEASURE)
}

/// Cell width of a single extended grapheme cluster under the Unifont renderer policy.
///
/// Matches `wros-graphics/src/unifont.rs` (`symbol.width().clamp(1, 2)` via `unicode-width`
/// 0.2.2 `UnicodeWidthStr::width`): zero-width control/format clusters take 0 cells,
/// narrow graphemes (including base + combining marks) take 1 cell, and wide CJK / emoji
/// graphemes take 2 cells.
pub fn grapheme_cell_width(grapheme: &str) -> usize {
    if matches!(grapheme.as_bytes(), [b' '..=b'~']) {
        return 1;
    }
    let w = UnicodeWidthStr::width(grapheme);
    if w == 0 { 0 } else { w.min(2) }
}

/// Configuration for laying out a chapter or block window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutOptions {
    /// Available pane width in terminal cells.
    pub pane_width: usize,
    /// Rows reserved for a figure box before dimensions are probed.
    pub default_figure_height: usize,
    /// Memory budget for the projected layout (defaults to [`MAX_LAYOUT_MEMORY_BYTES`]).
    pub max_memory_bytes: usize,
}

impl LayoutOptions {
    /// Create layout options for a pane of `pane_width` cells using default budgets.
    pub fn for_width(pane_width: usize) -> Self {
        Self {
            pane_width,
            default_figure_height: DEFAULT_FIGURE_BOX_HEIGHT,
            max_memory_bytes: MAX_LAYOUT_MEMORY_BYTES,
        }
    }
}

/// Stable logical position inside a [`ChapterStream`], independent of terminal width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalPosition {
    /// Index of the block in `ChapterStream.blocks`.
    pub block_index: usize,
    /// Stable XHTML structural anchor of the block or inline run.
    pub anchor: NodeAnchor,
    /// UTF-8 byte offset within the block's logical text (always on a grapheme boundary).
    pub byte_offset: usize,
}

/// Visual styling flags for a [`DisplaySpan`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub is_note_ref: bool,
    pub is_notice: bool,
}

/// A contiguous styled visual span placed at explicit cell coordinates on a [`DisplayLine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplaySpan {
    /// 0-based starting cell column within the reading measure.
    pub start_cell: usize,
    /// Display width in cells.
    pub cell_width: usize,
    /// Visual text for this span (after per-line bidi reordering).
    pub text: String,
    pub style: SpanStyle,
    /// Navigable internal link target, if any.
    pub link: Option<Arc<LinkTarget>>,
}

/// Reverse-map entry linking a visual cell span on a line back to its logical position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellMapping {
    start_cell: u16,
    cell_width: u8,
    anchor: u8,
    byte_offset: u32,
}

impl CellMapping {
    pub fn start_cell(&self) -> usize {
        usize::from(self.start_cell)
    }

    pub fn cell_width(&self) -> usize {
        usize::from(self.cell_width)
    }

    pub fn byte_offset(&self) -> usize {
        self.byte_offset as usize
    }
}

/// Reserved rectangle for a figure or single-picture fixed page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigureBox {
    pub figure_id: String,
    pub image_path: Option<String>,
    pub alt: Option<String>,
    pub block_index: usize,
    pub anchor: Arc<NodeAnchor>,
    /// First display line index occupied by this figure's reserved box.
    pub start_line: usize,
    /// Number of display lines reserved for the box.
    pub height: usize,
    /// Width in cells reserved for the box.
    pub width: usize,
}

/// Kind of a [`DisplayLine`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayLineKind {
    Text,
    Blank,
    /// One reserved row inside a figure box (0-based row offset within the box).
    FigurePlaceholder {
        figure_id: String,
        row: usize,
    },
}

/// A single laid-out display line with visual spans and a cell-to-logical reverse map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayLine {
    pub block_index: usize,
    pub anchor: Arc<NodeAnchor>,
    pub kind: DisplayLineKind,
    /// Leading indent in cells.
    pub indent: usize,
    /// True when this line is a wrapped continuation of a verse/preformatted line.
    pub is_continuation: bool,
    /// True when the line's paragraph base direction is right-to-left.
    pub rtl: bool,
    pub spans: Vec<DisplaySpan>,
    pub cells: Vec<CellMapping>,
    anchors: Vec<Arc<NodeAnchor>>,
    /// Earliest logical byte offset represented on this line.
    pub first_logical_offset: Option<usize>,
}

impl DisplayLine {
    /// Resolve a cell's source anchor without allocating.
    pub fn cell_anchor(&self, cell: &CellMapping) -> &NodeAnchor {
        &self.anchors[usize::from(cell.anchor)]
    }

    /// Materialize a stable position when moving the caret or saving a place.
    pub fn logical_position(&self, cell: &CellMapping) -> LogicalPosition {
        LogicalPosition {
            block_index: self.block_index,
            anchor: self.cell_anchor(cell).clone(),
            byte_offset: cell.byte_offset(),
        }
    }

    /// Concatenate visual span texts (for testing and plain-text inspection).
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for span in &self.spans {
            out.push_str(&span.text);
        }
        out
    }

    /// Total cell extent on this line (`max(start_cell + cell_width)`).
    pub fn max_cell(&self) -> usize {
        self.spans
            .iter()
            .map(|s| s.start_cell + s.cell_width)
            .max()
            .unwrap_or(0)
    }
}

/// Laid-out projection of a chapter (or a lazy block window of a chapter).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterLayout {
    pub measure: usize,
    pub block_range: Range<usize>,
    /// Logical row coordinates, before live picture boxes are inserted.
    pub row_range: Range<usize>,
    pub lines: Vec<DisplayLine>,
    pub figures: Vec<FigureBox>,
    pub estimated_bytes: usize,
}

impl ChapterLayout {
    /// Lay out an entire [`ChapterStream`] for `options`.
    pub fn layout_chapter(
        chapter: &ChapterStream,
        options: LayoutOptions,
    ) -> Result<Self, EpubError> {
        Self::layout_block_range(chapter, 0..chapter.blocks.len(), options)
    }

    /// Lay out a lazy slice `block_range` of `chapter.blocks` for `options`.
    ///
    /// Keeps memory bounded by `options.max_memory_bytes` (default 16 MiB).
    pub fn layout_block_range(
        chapter: &ChapterStream,
        block_range: Range<usize>,
        options: LayoutOptions,
    ) -> Result<Self, EpubError> {
        let start = block_range.start.min(chapter.blocks.len());
        let end = block_range.end.min(chapter.blocks.len()).max(start);
        let range = start..end;
        let mut builder = LayoutBuilder::new(options, 0..usize::MAX, &|| Ok(()));
        builder.visit(chapter, range.clone(), false)?;
        Ok(builder.finish(range))
    }

    /// Lay out a single block lazily.
    pub fn layout_block(
        chapter: &ChapterStream,
        block_index: usize,
        options: LayoutOptions,
    ) -> Result<Vec<DisplayLine>, EpubError> {
        let end = (block_index + 1).min(chapter.blocks.len());
        let start = block_index.min(end);
        let layout = Self::layout_block_range(chapter, start..end, options)?;
        Ok(layout.lines)
    }

    /// Reverse map: look up the [`LogicalPosition`] at display `(line_index, cell)`.
    pub fn position_at(&self, line_index: usize, cell: usize) -> Option<LogicalPosition> {
        let line = self.lines.get(line_index)?;
        for mapping in &line.cells {
            if (mapping.start_cell()..mapping.start_cell() + mapping.cell_width()).contains(&cell) {
                return Some(line.logical_position(mapping));
            }
        }
        None
    }

    /// Return the first visible [`LogicalPosition`] at or after `top_line` (for resize reflow).
    pub fn first_visible_position(&self, top_line: usize) -> Option<LogicalPosition> {
        for (index, line) in self.lines.iter().enumerate().skip(top_line) {
            if let Some(min_cell) = line.cells.iter().min_by_key(|m| m.byte_offset()) {
                return Some(line.logical_position(min_cell));
            }
            if matches!(line.kind, DisplayLineKind::FigurePlaceholder { .. })
                || self
                    .figures
                    .binary_search_by_key(&index, |fig| fig.start_line)
                    .is_ok()
            {
                return Some(LogicalPosition {
                    block_index: line.block_index,
                    anchor: (*line.anchor).clone(),
                    byte_offset: 0,
                });
            }
        }
        None
    }

    /// Forward map: find the display line index containing `pos`.
    pub fn line_for_position(&self, pos: &LogicalPosition) -> Option<usize> {
        if pos.byte_offset == 0
            && let Some(figure) = self.figures.iter().find(|figure| {
                figure.block_index == pos.block_index && *figure.anchor == pos.anchor
            })
        {
            return Some(figure.start_line);
        }
        // Exact anchor + cell match first (distinguishes figure description from caption).
        for (line_idx, line) in self.lines.iter().enumerate() {
            if line.block_index != pos.block_index {
                continue;
            }
            if line
                .cells
                .iter()
                .any(|m| m.byte_offset() == pos.byte_offset && line.cell_anchor(m) == &pos.anchor)
            {
                return Some(line_idx);
            }
        }
        // Fallback to byte-offset match within the block.
        for (line_idx, line) in self.lines.iter().enumerate() {
            if line.block_index != pos.block_index {
                continue;
            }
            if line
                .cells
                .iter()
                .any(|m| m.byte_offset() == pos.byte_offset)
            {
                return Some(line_idx);
            }
        }
        // Fallback: closest line in the same block whose first_logical_offset <= pos.byte_offset.
        let mut best: Option<usize> = None;
        for (line_idx, line) in self.lines.iter().enumerate() {
            if line.block_index != pos.block_index {
                continue;
            }
            if let Some(first_off) = line.first_logical_offset {
                if first_off <= pos.byte_offset {
                    best = Some(line_idx);
                }
            } else if best.is_none()
                && matches!(line.kind, DisplayLineKind::FigurePlaceholder { .. })
            {
                best = Some(line_idx);
            }
        }
        best
    }

    /// Change the reserved rows ahead of a figure's live alternative and caption.
    /// Keep the viewport on its existing logical row as earlier boxes change.
    pub fn resize_figure(&mut self, index: usize, height: usize, top: &mut usize, budget: usize) {
        let figure = &mut self.figures[index];
        let old = figure.height;
        if old == height {
            return;
        }
        let start = figure.start_line;
        let old_capacity = self.lines.capacity();
        let stored_ids: usize = self.lines[start..start + old]
            .iter()
            .map(|line| match &line.kind {
                DisplayLineKind::FigurePlaceholder { figure_id, .. } => figure_id.capacity(),
                _ => 0,
            })
            .sum();
        let new_len = self.lines.len() - old + height;
        let cost = self.estimated_bytes - stored_ids
            + height * figure.figure_id.len()
            + new_len.saturating_sub(old_capacity) * size_of::<DisplayLine>();
        if height > old && (cost > budget || self.lines.try_reserve_exact(height - old).is_err()) {
            return;
        }
        self.lines.splice(
            start..start + old,
            (0..height).map(|row| DisplayLine {
                block_index: figure.block_index,
                anchor: figure.anchor.clone(),
                kind: DisplayLineKind::FigurePlaceholder {
                    figure_id: figure.figure_id.clone(),
                    row,
                },
                indent: 0,
                is_continuation: false,
                rtl: false,
                spans: Vec::new(),
                cells: Vec::new(),
                anchors: Vec::new(),
                first_logical_offset: None,
            }),
        );
        figure.height = height;
        self.estimated_bytes =
            cost + (self.lines.capacity() - old_capacity.max(new_len)) * size_of::<DisplayLine>();
        for next in &mut self.figures[index + 1..] {
            next.start_line = next.start_line - old + height;
        }
        if *top > start {
            *top = if *top >= start + old {
                *top - old + height
            } else {
                (*top).min(start + height.saturating_sub(1))
            };
        }
    }

    /// Forward map: find the exact visual `(line_index, start_cell)` for `pos`.
    pub fn cell_for_position(&self, pos: &LogicalPosition) -> Option<(usize, usize)> {
        for (line_idx, line) in self.lines.iter().enumerate() {
            if line.block_index != pos.block_index {
                continue;
            }
            if let Some(m) = line
                .cells
                .iter()
                .find(|m| m.byte_offset() == pos.byte_offset && line.cell_anchor(m) == &pos.anchor)
            {
                return Some((line_idx, m.start_cell()));
            }
        }
        for (line_idx, line) in self.lines.iter().enumerate() {
            if line.block_index != pos.block_index {
                continue;
            }
            if let Some(m) = line
                .cells
                .iter()
                .find(|m| m.byte_offset() == pos.byte_offset)
            {
                return Some((line_idx, m.start_cell()));
            }
        }
        None
    }

    /// Reflow `chapter` to `new_options` and return `(new_layout, new_top_line)` anchored at
    /// `anchor_pos` (the previous viewport's first visible logical position).
    pub fn reflow_around(
        chapter: &ChapterStream,
        anchor_pos: &LogicalPosition,
        new_options: LayoutOptions,
    ) -> Result<(Self, usize), EpubError> {
        let new_layout = Self::layout_chapter(chapter, new_options)?;
        let new_top = new_layout.line_for_position(anchor_pos).unwrap_or(0);
        Ok((new_layout, new_top))
    }
}

fn needs_blank_line_between(prev: &Block, next: &Block) -> bool {
    // Keep consecutive items of a list compact; separate all other blocks with a blank row.
    let item = |block: &Block| {
        matches!(
            block.kind,
            BlockKind::ListItem {
                continued: false,
                ..
            }
        )
    };
    !(item(prev) && item(next))
}

/// A width-specific index of row counts, with sparse wrap checkpoints inside
/// long paragraphs. No display rows or source text are retained here.
pub struct ChapterRows {
    options: LayoutOptions,
    starts: Vec<u32>,
    checkpoints: Vec<Checkpoint>,
    len: usize,
}

#[derive(Clone, Copy)]
struct Checkpoint {
    row: u32,
    group: u32,
    byte: u32,
}

const CHECKPOINT_ROWS: usize = 64;
pub const WINDOW_MARGIN_ROWS: usize = 64;
pub const READER_LAYOUT_BYTES: usize = MAX_LAYOUT_MEMORY_BYTES / 2;

impl ChapterRows {
    pub fn new(
        chapter: &ChapterStream,
        width: usize,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<Self, EpubError> {
        let mut options = LayoutOptions::for_width(width);
        options.default_figure_height = 0;
        options.max_memory_bytes = READER_LAYOUT_BYTES;
        let mut builder = LayoutBuilder::new(options, 0..0, check);
        let mut starts = Vec::with_capacity(chapter.blocks.len() + 1);
        let mut checkpoints = Vec::new();
        builder.record = Some((&mut starts, &mut checkpoints));
        builder.visit(chapter, 0..chapter.blocks.len(), true)?;
        let len = builder.row;
        starts.push(len as u32);
        checkpoints.shrink_to_fit();
        Ok(Self {
            options,
            starts,
            checkpoints,
            len,
        })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn measure(&self) -> usize {
        reading_measure(self.options.pane_width)
    }

    /// Paint a viewport and a margin in both directions. If unusually dense
    /// styling or anchors fill the budget, give the viewport the whole budget.
    pub fn window(
        &self,
        chapter: &ChapterStream,
        top: usize,
        rows: usize,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<ChapterLayout, EpubError> {
        let top = top.min(self.len.saturating_sub(1));
        let end = top.saturating_add(rows.max(1)).min(self.len);
        let window =
            top.saturating_sub(WINDOW_MARGIN_ROWS)..(end + WINDOW_MARGIN_ROWS).min(self.len);
        match self.paint(chapter, window, check) {
            Err(EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes)) => {
                self.paint(chapter, top..end, check)
            }
            result => result,
        }
    }

    fn paint(
        &self,
        chapter: &ChapterStream,
        rows: Range<usize>,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<ChapterLayout, EpubError> {
        let start = self.starts[..chapter.blocks.len()]
            .partition_point(|&row| (row as usize) <= rows.start)
            .saturating_sub(1);
        let mut builder = LayoutBuilder::new(self.options, rows, check);
        if !chapter.blocks.is_empty() {
            builder.row = self.starts[start] as usize;
        }
        builder.checkpoints = &self.checkpoints;
        builder.visit(chapter, start..chapter.blocks.len(), true)?;
        let end = self.starts[..chapter.blocks.len()]
            .partition_point(|&row| (row as usize) < builder.row)
            .max(start);
        Ok(builder.finish(start..end))
    }

    pub fn row_for_position(
        &self,
        chapter: &ChapterStream,
        pos: &LogicalPosition,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<Option<usize>, EpubError> {
        self.seek_position(chapter, pos, Seek::Offset(pos.byte_offset), check)
    }

    /// Restore a position captured from the viewport, including image descriptions.
    pub fn row_for_reflow(
        &self,
        chapter: &ChapterStream,
        pos: &LogicalPosition,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<Option<usize>, EpubError> {
        let seek = if chapter.blocks.get(pos.block_index).is_some_and(|block| {
            matches!(block.kind, BlockKind::Figure(_)) && block.anchor == pos.anchor
        }) {
            Seek::FigureDescription(pos.byte_offset)
        } else {
            Seek::Offset(pos.byte_offset)
        };
        self.seek_position(chapter, pos, seek, check)
    }

    fn seek_position(
        &self,
        chapter: &ChapterStream,
        pos: &LogicalPosition,
        seek: Seek<'_>,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<Option<usize>, EpubError> {
        if pos.block_index >= chapter.blocks.len() {
            return Ok(
                (chapter.blocks.is_empty() && pos.block_index == 0 && self.len != 0).then_some(0),
            );
        }
        let mut builder = LayoutBuilder::new(self.options, 0..0, check);
        builder.row = self.starts[pos.block_index] as usize;
        builder.seek = seek;
        builder.visit(chapter, pos.block_index..pos.block_index + 1, true)?;
        Ok(builder.landing)
    }

    pub fn row_for_anchor(
        &self,
        chapter: &ChapterStream,
        anchor: &NodeAnchor,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<Option<usize>, EpubError> {
        let mut builder = LayoutBuilder::new(self.options, 0..0, check);
        builder.seek = Seek::Anchor(&anchor.element_path);
        builder.visit(chapter, 0..chapter.blocks.len(), true)?;
        Ok(builder.landing)
    }
}

enum Seek<'a> {
    None,
    Offset(usize),
    FigureDescription(usize),
    Anchor(&'a [u32]),
}

struct GraphemeUnit<'a> {
    text: &'a str,
    byte_start: usize,
    cell_width: usize,
    run: &'a Run,
    style: SpanStyle,
}

struct LayoutBuilder<'a> {
    measure: usize,
    options: LayoutOptions,
    lines: Vec<DisplayLine>,
    figures: Vec<FigureBox>,
    anchors: HashSet<Arc<NodeAnchor>>,
    links: HashSet<Arc<LinkTarget>>,
    estimated_bytes: usize,
    direction: Option<Level>,
    rows: Range<usize>,
    row: usize,
    record: Option<(&'a mut Vec<u32>, &'a mut Vec<Checkpoint>)>,
    checkpoints: &'a [Checkpoint],
    seek: Seek<'a>,
    landing: Option<usize>,
    stopped: bool,
    check: &'a dyn Fn() -> Result<(), EpubError>,
}

impl<'a> LayoutBuilder<'a> {
    fn new(
        options: LayoutOptions,
        rows: Range<usize>,
        check: &'a dyn Fn() -> Result<(), EpubError>,
    ) -> Self {
        Self {
            measure: reading_measure(options.pane_width),
            options,
            lines: Vec::new(),
            figures: Vec::new(),
            anchors: HashSet::new(),
            links: HashSet::new(),
            estimated_bytes: 0,
            direction: None,
            rows,
            row: 0,
            record: None,
            checkpoints: &[],
            seek: Seek::None,
            landing: None,
            stopped: false,
            check,
        }
    }

    fn painting(&self) -> bool {
        self.rows.contains(&self.row)
    }

    fn done(&self) -> bool {
        self.stopped || (!self.rows.is_empty() && self.row >= self.rows.end)
    }

    fn visit(
        &mut self,
        chapter: &ChapterStream,
        range: Range<usize>,
        leading_separator: bool,
    ) -> Result<(), EpubError> {
        // The first block owns the fixed-layout notice, if present.
        if range.start == 0 {
            if let Some((starts, _)) = &mut self.record
                && !chapter.blocks.is_empty()
            {
                starts.push(0);
            }
            match &chapter.layout {
                FixedLayoutKind::Reflowable => {}
                FixedLayoutKind::SinglePicturePage { .. }
                    if let Some(Block {
                        kind: BlockKind::Figure(fig),
                        anchor,
                    }) = chapter.blocks.first() =>
                {
                    self.emit_figure(0, anchor, fig)?;
                    if let Some((starts, _)) = &mut self.record {
                        starts.resize(chapter.blocks.len(), self.row as u32);
                    }
                    return Ok(());
                }
                _ => {
                    let root_anchor = NodeAnchor {
                        element_path: vec![1],
                        id: None,
                        text_step: None,
                    };
                    self.emit_notice(
                        0,
                        &root_anchor,
                        "This page's original layout is not kept.",
                        false,
                    )?;
                    if chapter.blocks.is_empty() {
                        self.emit_notice(
                            0,
                            &root_anchor,
                            "This fixed-layout page contains no readable text.",
                            true,
                        )?;
                    }
                    self.emit_blank(0, &root_anchor)?;
                }
            }
        }

        // A window can start in the middle of an item. Remember the
        // initial paragraph at each depth, including across nested lists.
        let mut starts = std::collections::HashMap::new();
        for block_index in range.clone() {
            if self.done() {
                break;
            }
            (self.check)()?;
            if block_index != 0
                && let Some((starts, _)) = &mut self.record
            {
                starts.push(self.row as u32);
            }
            let block = &chapter.blocks[block_index];
            self.direction = (1..=block.anchor.element_path.len())
                .rev()
                .find_map(|length| chapter.directions.get(&block.anchor.element_path[..length]))
                .and_then(|direction| match direction {
                    Direction::Auto => None,
                    Direction::LeftToRight => Some(Level::ltr()),
                    Direction::RightToLeft => Some(Level::rtl()),
                });
            // A window/index entry includes the separator before its first
            // block. The independent block-range API keeps its old behavior.
            if block_index > 0
                && (leading_separator || block_index > range.start)
                && needs_blank_line_between(&chapter.blocks[block_index - 1], block)
            {
                self.emit_blank(block_index, &block.anchor)?;
            }
            if !self.done() {
                let mut first = block;
                if let BlockKind::ListItem {
                    item,
                    depth,
                    continued,
                    ..
                } = &block.kind
                {
                    if let Some(&(previous, opening)) = starts.get(depth) {
                        if previous == *item {
                            first = opening;
                        }
                    } else if *continued {
                        for other in chapter.blocks[..block_index].iter().rev() {
                            if let BlockKind::ListItem {
                                item: earlier,
                                depth: d,
                                continued,
                                ..
                            } = other.kind
                                && d == *depth
                            {
                                if earlier != *item {
                                    break;
                                }
                                first = other;
                                if !continued {
                                    break;
                                }
                            }
                        }
                    }
                    starts.insert(*depth, (*item, first));
                }
                self.emit_block(block_index, block, first)?;
            }
        }
        Ok(())
    }

    fn charge(&mut self, bytes: usize) -> Result<(), EpubError> {
        self.estimated_bytes = self
            .estimated_bytes
            .checked_add(bytes)
            .filter(|&total| total <= self.options.max_memory_bytes)
            .ok_or(EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes))?;
        Ok(())
    }

    fn anchor(&mut self, anchor: &NodeAnchor) -> Result<Arc<NodeAnchor>, EpubError> {
        if let Some(shared) = self.anchors.get(anchor) {
            return Ok(Arc::clone(shared));
        }
        let shared = Arc::new(anchor.clone());
        self.charge(
            arc_bytes::<NodeAnchor>()
                + shared.element_path.capacity() * size_of::<u32>()
                + shared.id.as_ref().map_or(0, String::capacity),
        )?;
        self.anchors.insert(Arc::clone(&shared));
        Ok(shared)
    }

    fn link(&mut self, link: &LinkTarget) -> Result<Arc<LinkTarget>, EpubError> {
        if let Some(shared) = self.links.get(link) {
            return Ok(Arc::clone(shared));
        }
        let shared = Arc::new(link.clone());
        self.charge(
            arc_bytes::<LinkTarget>()
                + shared.path.capacity()
                + shared.fragment.as_ref().map_or(0, String::capacity),
        )?;
        self.links.insert(Arc::clone(&shared));
        Ok(shared)
    }

    fn push_line(&mut self, line: DisplayLine) -> Result<(), EpubError> {
        let mut cost = line.spans.capacity() * size_of::<DisplaySpan>()
            + line.cells.capacity() * size_of::<CellMapping>()
            + line.anchors.capacity() * size_of::<Arc<NodeAnchor>>();
        cost += line
            .spans
            .iter()
            .map(|span| span.text.capacity())
            .sum::<usize>();
        if let DisplayLineKind::FigurePlaceholder { figure_id, .. } = &line.kind {
            cost += figure_id.capacity();
        }
        self.charge(cost)?;
        if self.lines.len() == self.lines.capacity() {
            let extra = if self.rows.is_empty() || self.rows.end == usize::MAX {
                16
            } else {
                (self.rows.len() - self.lines.len()).min(16)
            };
            let old = self.lines.capacity();
            self.charge(extra * size_of::<DisplayLine>())?;
            self.lines
                .try_reserve_exact(extra)
                .map_err(|_| EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes))?;
            self.charge((self.lines.capacity() - old - extra) * size_of::<DisplayLine>())?;
        }
        self.lines.push(line);
        Ok(())
    }

    fn seek_row(&mut self, anchor: &NodeAnchor, byte: Option<usize>) {
        match self.seek {
            Seek::Offset(offset) | Seek::FigureDescription(offset) => {
                if byte.is_some_and(|start| start <= offset) {
                    self.landing = Some(self.row);
                } else if byte.is_some() {
                    self.stopped = true;
                }
            }
            Seek::Anchor(path) if anchor.element_path.as_slice() >= path => {
                self.landing = Some(self.row);
                self.stopped = true;
            }
            _ => {}
        }
    }

    fn emit_blank(&mut self, block_index: usize, anchor: &NodeAnchor) -> Result<(), EpubError> {
        if self.done() {
            return Ok(());
        }
        self.seek_row(anchor, None);
        let draw = self.painting();
        self.row += 1;
        if !draw {
            return Ok(());
        }
        let anchor = self.anchor(anchor)?;
        self.push_line(DisplayLine {
            block_index,
            anchor,
            kind: DisplayLineKind::Blank,
            indent: 0,
            is_continuation: false,
            rtl: false,
            spans: Vec::new(),
            cells: Vec::new(),
            anchors: Vec::new(),
            first_logical_offset: None,
        })
    }

    /// A display-only line. When `mapped` is false its cells carry no source
    /// positions, so a search or bookmark in the text that follows cannot land on it.
    fn emit_notice(
        &mut self,
        block_index: usize,
        anchor: &NodeAnchor,
        text: &str,
        mapped: bool,
    ) -> Result<(), EpubError> {
        let run = Run {
            anchor: anchor.clone(),
            text: text.to_owned(),
            style: Default::default(),
            link: None,
            is_note_ref: false,
        };
        let style_override = SpanStyle {
            italic: true,
            is_notice: true,
            ..Default::default()
        };
        self.wrap_runs(
            block_index,
            anchor,
            &[run],
            0,
            0,
            None,
            None,
            style_override,
            0,
            false,
            mapped,
        )?;
        Ok(())
    }

    fn emit_block(
        &mut self,
        block_index: usize,
        block: &Block,
        first: &Block,
    ) -> Result<(), EpubError> {
        match &block.kind {
            BlockKind::Heading { level: _, runs } => {
                let style = SpanStyle {
                    bold: true,
                    ..Default::default()
                };
                self.emit_wrapped_runs(block_index, &block.anchor, runs, 0, 0, None, style, 0)
            }
            BlockKind::Paragraph { runs } => self.emit_wrapped_runs(
                block_index,
                &block.anchor,
                runs,
                0,
                0,
                None,
                SpanStyle::default(),
                0,
            ),
            BlockKind::ListItem {
                ordered,
                number,
                depth,
                continued,
                runs,
                ..
            } => {
                let base_indent = (depth.min(&6) * 2).min(self.measure.saturating_sub(4));
                let marker = if *ordered {
                    format!("{}. ", number.unwrap_or(1))
                } else {
                    "• ".to_owned()
                };
                let marker_w: usize = marker.graphemes(true).map(grapheme_cell_width).sum();
                let first_runs = match &first.kind {
                    BlockKind::ListItem { runs, .. } => runs,
                    _ => runs,
                };
                let opening_width = |runs: &[Run]| {
                    runs.iter()
                        .find_map(|run| run.text.graphemes(true).next())
                        .map_or(1, grapheme_cell_width)
                };
                let first_width = opening_width(first_runs);
                if *continued {
                    let width = first_width.max(opening_width(runs));
                    let indent = if base_indent + marker_w + width > self.measure {
                        base_indent
                    } else {
                        base_indent + marker_w
                    };
                    return self.emit_wrapped_runs(
                        block_index,
                        &block.anchor,
                        runs,
                        indent,
                        indent.min(self.measure.saturating_sub(2)),
                        None,
                        SpanStyle::default(),
                        0,
                    );
                }
                let prefix = if base_indent + marker_w + first_width > self.measure {
                    let run = Run {
                        anchor: block.anchor.clone(),
                        text: marker,
                        style: Default::default(),
                        link: None,
                        is_note_ref: false,
                    };
                    self.wrap_runs(
                        block_index,
                        &block.anchor,
                        &[run],
                        base_indent,
                        base_indent,
                        None,
                        None,
                        SpanStyle::default(),
                        0,
                        false,
                        false,
                    )?;
                    None
                } else {
                    Some((marker, SpanStyle::default()))
                };
                let cont_indent = if prefix.is_some() {
                    (base_indent + marker_w).min(self.measure.saturating_sub(2))
                } else {
                    base_indent
                };
                self.emit_wrapped_runs(
                    block_index,
                    &block.anchor,
                    runs,
                    base_indent,
                    cont_indent,
                    prefix,
                    SpanStyle::default(),
                    0,
                )
            }
            BlockKind::BlockQuote { depth, runs } => {
                let levels = (*depth).clamp(1, 4);
                let gutter = "│ ".repeat(levels);
                let gutter_w: usize = gutter.graphemes(true).map(grapheme_cell_width).sum();
                let capped_gutter = if gutter_w + 2 <= self.measure {
                    gutter
                } else {
                    "│ ".to_owned()
                };
                let prefix_w: usize = capped_gutter.graphemes(true).map(grapheme_cell_width).sum();
                self.emit_wrapped_runs_with_every_line_prefix(
                    block_index,
                    &block.anchor,
                    runs,
                    &capped_gutter,
                    prefix_w,
                    SpanStyle {
                        italic: true,
                        ..Default::default()
                    },
                )
            }
            BlockKind::Preformatted { lines } => self.emit_verse(block_index, &block.anchor, lines),
            BlockKind::Table(table) => self.emit_table(block_index, &block.anchor, table),
            BlockKind::Figure(fig) => self.emit_figure(block_index, &block.anchor, fig),
        }
    }

    fn emit_verse(
        &mut self,
        block_index: usize,
        anchor: &NodeAnchor,
        verse_lines: &[VerseLine],
    ) -> Result<(), EpubError> {
        let mut byte_cursor = 0usize;
        let max_indent = self.measure.saturating_sub(8).min(16);
        for vline in verse_lines {
            if self.done() {
                break;
            }
            if vline.runs.is_empty() || vline.runs.iter().all(|r| r.text.trim().is_empty()) {
                self.emit_blank(block_index, anchor)?;
                // The row draws blank, but its source bytes still count.
                byte_cursor += vline.runs.iter().map(|run| run.text.len()).sum::<usize>() + 1;
                continue;
            }
            let indent = vline.indent.min(max_indent);
            let cont_indent = (indent + 2).min(self.measure.saturating_sub(4));
            let consumed = self.emit_wrapped_runs_returning_bytes(
                block_index,
                anchor,
                &vline.runs,
                indent,
                cont_indent,
                None,
                SpanStyle::default(),
                byte_cursor,
                true,
            )?;
            byte_cursor += consumed + 1;
        }
        Ok(())
    }

    fn emit_table(
        &mut self,
        block_index: usize,
        anchor: &NodeAnchor,
        table: &TableBlock,
    ) -> Result<(), EpubError> {
        let mut byte_cursor = 0usize;
        if table.complex {
            self.emit_notice(block_index, anchor, "Table shown as text", false)?;
        }
        if let Some(caption) = &table.caption {
            let run = Run {
                anchor: anchor.clone(),
                text: caption.clone(),
                style: Default::default(),
                link: None,
                is_note_ref: false,
            };
            let used = self.emit_wrapped_runs_returning_bytes(
                block_index,
                anchor,
                &[run],
                0,
                0,
                None,
                SpanStyle {
                    bold: true,
                    ..Default::default()
                },
                byte_cursor,
                false,
            )?;
            byte_cursor += used + 1;
        }
        for (row_idx, row) in table.rows.iter().enumerate() {
            if self.done() {
                break;
            }
            if row_idx > 0 {
                self.emit_blank(block_index, anchor)?;
            }
            for field in &row.fields {
                if self.done() {
                    break;
                }
                let mut runs = Vec::new();
                if let Some(header) = &field.header {
                    runs.push(Run {
                        anchor: anchor.clone(),
                        text: format!("{header}: "),
                        style: super::chapter::RunStyle {
                            strong: true,
                            emphasis: false,
                        },
                        link: None,
                        is_note_ref: false,
                    });
                }
                runs.push(Run {
                    anchor: anchor.clone(),
                    text: field.value.clone(),
                    style: Default::default(),
                    link: None,
                    is_note_ref: false,
                });
                let used = self.emit_wrapped_runs_returning_bytes(
                    block_index,
                    anchor,
                    &runs,
                    0,
                    2.min(self.measure.saturating_sub(2)),
                    None,
                    SpanStyle::default(),
                    byte_cursor,
                    false,
                )?;
                byte_cursor += used + 1;
            }
        }
        Ok(())
    }

    fn emit_figure(
        &mut self,
        block_index: usize,
        anchor: &NodeAnchor,
        fig: &FigureBlock,
    ) -> Result<(), EpubError> {
        let height = self.options.default_figure_height;
        let has_caption = fig.caption.iter().any(|run| !run.text.is_empty());
        self.seek_row(anchor, Some(0));
        if matches!(self.seek, Seek::FigureDescription(0))
            || (!has_caption && matches!(self.seek, Seek::Offset(0)))
        {
            self.stopped = true;
            return Ok(());
        }
        if self.painting() {
            let anchor = self.anchor(anchor)?;
            let fig_box = FigureBox {
                figure_id: fig.figure_id.clone(),
                image_path: fig.image_path.clone(),
                alt: fig.alt.clone(),
                block_index,
                anchor: Arc::clone(&anchor),
                start_line: self.lines.len(),
                height,
                width: self.measure,
            };
            self.charge(
                fig_box.figure_id.capacity()
                    + fig_box.image_path.as_ref().map_or(0, String::capacity)
                    + fig_box.alt.as_ref().map_or(0, String::capacity),
            )?;
            if self.figures.len() == self.figures.capacity() {
                let old = self.figures.capacity();
                self.charge(4 * size_of::<FigureBox>())?;
                self.figures
                    .try_reserve_exact(4)
                    .map_err(|_| EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes))?;
                self.charge((self.figures.capacity() - old - 4) * size_of::<FigureBox>())?;
            }
            self.figures.push(fig_box);
        }
        for row in 0..height {
            let draw = self.painting();
            self.row += 1;
            if draw {
                let anchor = self.anchor(anchor)?;
                self.push_line(DisplayLine {
                    block_index,
                    anchor,
                    kind: DisplayLineKind::FigurePlaceholder {
                        figure_id: fig.figure_id.clone(),
                        row,
                    },
                    indent: 0,
                    is_continuation: false,
                    rtl: false,
                    spans: Vec::new(),
                    cells: Vec::new(),
                    anchors: Vec::new(),
                    first_logical_offset: None,
                })?;
            }
        }

        if height == 0
            && (!has_caption
                || fig.alt.as_deref().is_some_and(|alt| {
                    !alt.bytes()
                        .eq(fig.caption.iter().flat_map(|run| run.text.bytes()))
                }))
        {
            let text = match fig.alt.as_deref() {
                Some(alt) => format!("[Image: {alt}]"),
                None => "[Image]".into(),
            };
            // Source text offsets are in the caption. Reflow can also seek the
            // description, whose displayed text has its own offsets.
            let mapped = !has_caption || !matches!(self.seek, Seek::Offset(_));
            self.emit_notice(block_index, anchor, &text, mapped)?;
            if matches!(self.seek, Seek::FigureDescription(_)) {
                return Ok(());
            }
        }
        if !fig.caption.is_empty() {
            self.emit_wrapped_runs(
                block_index,
                anchor,
                &fig.caption,
                0,
                0,
                None,
                SpanStyle {
                    italic: true,
                    ..Default::default()
                },
                0,
            )?;
        } else if height != 0
            && let Some(alt) = &fig.alt
        {
            let run = Run {
                anchor: anchor.clone(),
                text: alt.clone(),
                style: Default::default(),
                link: None,
                is_note_ref: false,
            };
            self.emit_wrapped_runs(
                block_index,
                anchor,
                &[run],
                0,
                0,
                None,
                SpanStyle {
                    italic: true,
                    ..Default::default()
                },
                0,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_wrapped_runs(
        &mut self,
        block_index: usize,
        anchor: &NodeAnchor,
        runs: &[Run],
        first_indent: usize,
        cont_indent: usize,
        first_prefix: Option<(String, SpanStyle)>,
        base_style: SpanStyle,
        base_byte_offset: usize,
    ) -> Result<(), EpubError> {
        let _ = self.emit_wrapped_runs_returning_bytes(
            block_index,
            anchor,
            runs,
            first_indent,
            cont_indent,
            first_prefix,
            base_style,
            base_byte_offset,
            false,
        )?;
        Ok(())
    }

    fn emit_wrapped_runs_with_every_line_prefix(
        &mut self,
        block_index: usize,
        anchor: &NodeAnchor,
        runs: &[Run],
        prefix: &str,
        prefix_width: usize,
        base_style: SpanStyle,
    ) -> Result<(), EpubError> {
        self.wrap_runs(
            block_index,
            anchor,
            runs,
            prefix_width,
            prefix_width,
            None,
            Some((prefix, prefix_width)),
            base_style,
            0,
            false,
            true,
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_wrapped_runs_returning_bytes(
        &mut self,
        block_index: usize,
        block_anchor: &NodeAnchor,
        runs: &[Run],
        first_indent: usize,
        cont_indent: usize,
        first_prefix: Option<(String, SpanStyle)>,
        base_style: SpanStyle,
        base_byte_offset: usize,
        mark_continuations: bool,
    ) -> Result<usize, EpubError> {
        self.wrap_runs(
            block_index,
            block_anchor,
            runs,
            first_indent,
            cont_indent,
            first_prefix,
            None,
            base_style,
            base_byte_offset,
            mark_continuations,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn wrap_runs(
        &mut self,
        block_index: usize,
        block_anchor: &NodeAnchor,
        runs: &[Run],
        first_indent: usize,
        cont_indent: usize,
        mut first_prefix: Option<(String, SpanStyle)>,
        every_prefix: Option<(&str, usize)>,
        base_style: SpanStyle,
        base: usize,
        mark_continuations: bool,
        mapped: bool,
    ) -> Result<usize, EpubError> {
        if self.done() || runs.is_empty() {
            return Ok(0);
        }
        let (text, starts): (Cow<'_, str>, Cow<'_, [usize]>) = if let [run] = runs {
            (Cow::Borrowed(&run.text), Cow::Borrowed(&[0]))
        } else {
            let mut text = String::with_capacity(runs.iter().map(|r| r.text.len()).sum());
            let mut starts = Vec::with_capacity(runs.len());
            for run in runs {
                starts.push(text.len());
                text.push_str(&run.text);
            }
            (Cow::Owned(text), Cow::Owned(starts))
        };
        let group = self.row;
        let mut offset = 0;
        if group < self.rows.start
            && let Some(point) = self
                .checkpoints
                .get(
                    self.checkpoints
                        .partition_point(|p| p.row as usize <= self.rows.start)
                        .wrapping_sub(1),
                )
                .filter(|p| p.group as usize == group)
        {
            self.row = point.row as usize;
            offset = point.byte as usize;
        }
        let mut bidi = None;
        let mut prefix_width = first_prefix.as_ref().map_or(0, |(prefix, _)| {
            prefix.graphemes(true).map(grapheme_cell_width).sum()
        });
        while offset < text.len() && !self.done() {
            if self.row.is_multiple_of(CHECKPOINT_ROWS) {
                (self.check)()?;
            }
            if self.row != group
                && (self.row - group).is_multiple_of(CHECKPOINT_ROWS)
                && let Some((_, checkpoints)) = &mut self.record
            {
                checkpoints.push(Checkpoint {
                    row: self.row as u32,
                    group: group as u32,
                    byte: offset as u32,
                });
            }
            let first = self.row == group;
            let indent = if first { first_indent } else { cont_indent };
            let avail = self
                .measure
                .saturating_sub(indent + if first { prefix_width } else { 0 })
                .max(1);
            let Some(wrapped) = wrap_next(&text, offset, avail, !first && !mark_continuations)
            else {
                break;
            };
            offset = wrapped.next;
            if wrapped.visible.is_empty() {
                if wrapped.blank {
                    self.emit_blank(block_index, block_anchor)?;
                }
                continue;
            }
            self.seek_row(block_anchor, mapped.then_some(base + wrapped.visible.start));
            if let Seek::Anchor(path) = self.seek
                && !self.stopped
                && mapped
            {
                let first = starts.partition_point(|&at| at <= wrapped.visible.start) - 1;
                let end = starts.partition_point(|&at| at < wrapped.visible.end);
                if runs[first..end]
                    .iter()
                    .any(|r| r.anchor.element_path.as_slice() >= path)
                {
                    self.landing = Some(self.row);
                    self.stopped = true;
                }
            }
            if self.painting() {
                let bidi = bidi
                    .get_or_insert_with(|| BidiContext::new(&text, self.direction))
                    .for_line(wrapped.visible.start);
                let mut run = starts.partition_point(|&at| at <= wrapped.visible.start) - 1;
                let units = text[wrapped.visible.clone()]
                    .grapheme_indices(true)
                    .map(|(at, g)| {
                        let byte_start = wrapped.visible.start + at;
                        while run + 1 < starts.len() && starts[run + 1] <= byte_start {
                            run += 1;
                        }
                        let run = &runs[run];
                        GraphemeUnit {
                            text: g,
                            byte_start,
                            cell_width: grapheme_cell_width(g),
                            run,
                            style: SpanStyle {
                                bold: base_style.bold || run.style.strong,
                                italic: base_style.italic || run.style.emphasis,
                                underline: base_style.underline || run.link.is_some(),
                                is_note_ref: base_style.is_note_ref || run.is_note_ref,
                                is_notice: base_style.is_notice,
                            },
                        }
                    });
                let prefix = if first { first_prefix.take() } else { None };
                let line = self.build_line(
                    block_index,
                    block_anchor,
                    units,
                    bidi,
                    indent,
                    prefix,
                    every_prefix,
                    base,
                    mark_continuations && !first,
                    mapped,
                    base + wrapped.visible.start,
                )?;
                self.push_line(line)?;
            }
            prefix_width = 0;
            self.row += 1;
        }
        Ok(text.len())
    }

    fn finish(self, block_range: Range<usize>) -> ChapterLayout {
        ChapterLayout {
            measure: self.measure,
            block_range,
            row_range: self.rows.start..self.rows.start + self.lines.len(),
            lines: self.lines,
            figures: self.figures,
            estimated_bytes: self.estimated_bytes,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_line<'t>(
        &mut self,
        block_index: usize,
        block_anchor: &NodeAnchor,
        units: impl Iterator<Item = GraphemeUnit<'t>>,
        bidi_info: Option<(Level, &[Level])>,
        indent: usize,
        prefix: Option<(String, SpanStyle)>,
        every_prefix: Option<(&str, usize)>,
        base: usize,
        is_continuation: bool,
        mapped: bool,
        first_offset: usize,
    ) -> Result<DisplayLine, EpubError> {
        let mut line = DisplayLine {
            block_index,
            anchor: self.anchor(block_anchor)?,
            kind: DisplayLineKind::Text,
            indent,
            is_continuation,
            rtl: false,
            spans: Vec::new(),
            cells: Vec::with_capacity(if mapped { self.measure } else { 0 }),
            anchors: Vec::new(),
            first_logical_offset: mapped.then_some(first_offset),
        };
        let mut col = indent;
        if let Some((text, width)) = every_prefix {
            line.spans.push(DisplaySpan {
                start_cell: 0,
                cell_width: width,
                text: text.to_owned(),
                style: SpanStyle::default(),
                link: None,
            });
        }
        if let Some((text, style)) = prefix {
            let width: usize = text.graphemes(true).map(grapheme_cell_width).sum();
            if width > 0 {
                line.spans.push(DisplaySpan {
                    start_cell: col,
                    cell_width: width,
                    text,
                    style,
                    link: None,
                });
                col += width;
            }
        }

        if let Some((level, resolved)) = bidi_info {
            line.rtl = level.is_rtl();
            let units: Vec<_> = units.filter(|u| u.cell_width > 0).collect();
            let mut levels: Vec<_> = units
                .iter()
                .map(|u| {
                    resolved
                        .get(u.byte_start + base - first_offset)
                        .copied()
                        .unwrap_or(level)
                })
                .collect();
            for (end, _) in levels
                .iter_mut()
                .zip(&units)
                .rev()
                .take_while(|(_, u)| is_space(u.text))
            {
                *end = level;
            }
            for index in BidiInfo::reorder_visual(&levels) {
                self.paint_unit(
                    &mut line,
                    &mut col,
                    &units[index],
                    base,
                    mapped,
                    levels[index].is_rtl(),
                )?;
            }
        } else {
            for unit in units {
                self.paint_unit(&mut line, &mut col, &unit, base, mapped, false)?;
            }
        }
        line.cells.shrink_to_fit();
        line.anchors.shrink_to_fit();
        line.spans.shrink_to_fit();
        for span in &mut line.spans {
            span.text.shrink_to_fit();
        }
        Ok(line)
    }

    fn paint_unit(
        &mut self,
        line: &mut DisplayLine,
        col: &mut usize,
        unit: &GraphemeUnit<'_>,
        base: usize,
        mapped: bool,
        rtl: bool,
    ) -> Result<(), EpubError> {
        let text = if rtl {
            match unit.text {
                "(" => ")",
                ")" => "(",
                "[" => "]",
                "]" => "[",
                "{" => "}",
                "}" => "{",
                "<" => ">",
                ">" => "<",
                _ => unit.text,
            }
        } else {
            unit.text
        };
        let w = unit.cell_width;
        if w == 0 {
            return Ok(());
        }
        if mapped {
            let anchor = if let Some(index) = line
                .anchors
                .iter()
                .position(|anchor| **anchor == unit.run.anchor)
            {
                index
            } else {
                let index = line.anchors.len();
                line.anchors.push(self.anchor(&unit.run.anchor)?);
                index
            };
            // At most 76 visible graphemes plus a possible wide-cell overflow.
            line.cells.push(CellMapping {
                start_cell: *col as u16,
                cell_width: w as u8,
                anchor: anchor as u8,
                byte_offset: (base + unit.byte_start) as u32,
            });
        }
        if let Some(last) = line.spans.last_mut()
            && last.start_cell + last.cell_width == *col
            && last.style == unit.style
            && last.link.as_deref() == unit.run.link.as_ref()
        {
            last.text.push_str(text);
            last.cell_width += w;
        } else {
            line.spans.push(DisplaySpan {
                start_cell: *col,
                cell_width: w,
                text: text.into(),
                style: unit.style,
                link: unit
                    .run
                    .link
                    .as_ref()
                    .map(|link| self.link(link))
                    .transpose()?,
            });
        }
        *col += w;
        Ok(())
    }
}

fn arc_bytes<T>() -> usize {
    size_of::<T>() + 2 * size_of::<usize>()
}

// The bidi library can allocate a run per character for alternating scripts.
// Long paragraphs use bounded context around each line, with the paragraph
// direction and the strong/number context at the edges of the slice.
// Short paragraphs keep the full Unicode bidi resolution.
const BIDI_CHUNK_BYTES: usize = 8 * 1024;

struct BidiContext<'a> {
    text: &'a str,
    direction: Option<Level>,
    ascii_ltr: bool,
    paragraph: Range<usize>,
    base: Level,
    chunk: Option<usize>,
    origin: usize,
    chunk_levels: Vec<Level>,
    info: Option<BidiInfo<'a>>,
}

impl<'a> BidiContext<'a> {
    fn new(text: &'a str, direction: Option<Level>) -> Self {
        let ascii_ltr = direction.is_none_or(|level| level.is_ltr()) && text.is_ascii();
        let info = (!ascii_ltr && text.len() <= 4 * BIDI_CHUNK_BYTES)
            .then(|| BidiInfo::new(text, direction))
            .filter(BidiInfo::has_rtl);
        Self {
            text,
            direction,
            ascii_ltr,
            paragraph: 0..0,
            base: Level::ltr(),
            chunk: None,
            origin: 0,
            chunk_levels: Vec::new(),
            info,
        }
    }

    fn for_line(&mut self, byte: usize) -> Option<(Level, &[Level])> {
        let text = self.text;
        if !self.ascii_ltr && text.len() > 4 * BIDI_CHUNK_BYTES {
            if !self.paragraph.contains(&byte) {
                let is_break = |c| bidi_class(c) == BidiClass::B;
                let start = text[..byte]
                    .rmatch_indices(is_break)
                    .next()
                    .map_or(0, |(byte, c)| byte + c.len());
                let end = text[byte..]
                    .match_indices(is_break)
                    .next()
                    .map_or(text.len(), |(at, c)| byte + at + c.len());
                self.paragraph = start..end;
                // The parser removes explicit embedding and isolate controls.
                self.base = self.direction.unwrap_or_else(|| {
                    text[start..end]
                        .chars()
                        .find_map(|c| match bidi_class(c) {
                            BidiClass::L => Some(Level::ltr()),
                            BidiClass::R | BidiClass::AL => Some(Level::rtl()),
                            _ => None,
                        })
                        .unwrap_or_else(Level::ltr)
                });
                self.chunk = None;
            }
            let chunk = (byte - self.paragraph.start) / BIDI_CHUNK_BYTES;
            if self.chunk != Some(chunk) {
                self.chunk = Some(chunk);
                let start = self.paragraph.start + chunk.saturating_sub(1) * BIDI_CHUNK_BYTES;
                self.origin = text.floor_char_boundary(start).max(self.paragraph.start);
                let end = text.ceil_char_boundary(
                    (self.paragraph.start + (chunk + 2) * BIDI_CHUNK_BYTES).min(self.paragraph.end),
                );
                // A neutral run can cross the whole overlap. Carry in the
                // preceding strong character (AL also affects European numbers)
                // and any more recent number without copying the omitted run.
                let mut strong = None;
                let mut number = None;
                for ch in text[self.paragraph.start..self.origin].chars().rev() {
                    match bidi_class(ch) {
                        BidiClass::L | BidiClass::R | BidiClass::AL => {
                            strong = Some(ch);
                            break;
                        }
                        BidiClass::AN | BidiClass::EN if number.is_none() => number = Some(ch),
                        _ => {}
                    }
                }
                let next = text[end..self.paragraph.end].chars().find(|&ch| {
                    matches!(
                        bidi_class(ch),
                        BidiClass::L | BidiClass::R | BidiClass::AL | BidiClass::AN | BidiClass::EN
                    )
                });
                let mut slice = String::with_capacity(end - self.origin + 12);
                slice.extend(strong);
                slice.extend(number);
                let prefix = slice.len();
                slice.push_str(&text[self.origin..end]);
                let content_end = slice.len();
                slice.extend(next);
                self.chunk_levels.clear();
                let resolved = BidiInfo::new(&slice, Some(self.base));
                self.chunk_levels
                    .extend_from_slice(&resolved.levels[prefix..content_end]);
            }
            return Some((self.base, &self.chunk_levels[byte - self.origin..]));
        }
        let info = self.info.as_ref()?;
        let index = info.paragraphs.partition_point(|p| p.range.end <= byte);
        let para = info.paragraphs.get(index)?;
        Some((para.level, &info.levels[byte..]))
    }
}

struct WrappedLine {
    visible: Range<usize>,
    next: usize,
    blank: bool,
}

fn is_space(g: &str) -> bool {
    g == " "
        || (g.len() != 1 || g.as_bytes()[0].is_ascii_whitespace())
            && g.chars().all(char::is_whitespace)
}

/// Wrap from a grapheme boundary, keeping only the current row's byte range.
/// The offset used to resume includes wrap spaces, so a sparse checkpoint
/// reproduces the same rows as a walk from the start of the paragraph.
fn wrap_next(
    text: &str,
    mut start: usize,
    avail: usize,
    trim_leading: bool,
) -> Option<WrappedLine> {
    let origin = start;
    let mut graphemes = text[origin..]
        .grapheme_indices(true)
        .map(|(i, g)| (origin + i, g))
        .peekable();
    let mut visible = start;
    let mut width = 0;
    let mut last_break = None;
    while let Some((at, g)) = graphemes.next() {
        let end = at + g.len();
        if matches!(g, "\n" | "\r\n") {
            if start == at && at != origin {
                return Some(WrappedLine {
                    visible: start..start,
                    next: end,
                    blank: false,
                });
            }
            return Some(WrappedLine {
                visible: start..at,
                next: end,
                blank: true,
            });
        }
        if trim_leading && start == at && is_space(g) {
            start = end;
            visible = end;
            continue;
        }
        let w = grapheme_cell_width(g);
        if width + w > avail {
            let (end, next) = if at == start {
                let next = graphemes
                    .peek()
                    .filter(|(_, g)| matches!(*g, "\n" | "\r\n"))
                    .map_or(end, |(_, g)| end + g.len());
                (end, next)
            } else {
                last_break.unwrap_or((visible, at))
            };
            return Some(WrappedLine {
                visible: start..end,
                next,
                blank: false,
            });
        }
        if !is_space(g) || at == start {
            visible = end;
        }
        width += w;
        if let Some(&(_, next)) = graphemes.peek()
            && (is_space(g)
                || (g == "-" && !is_space(next))
                || ((is_cjk_grapheme(g) || is_cjk_grapheme(next))
                    && !is_no_break_after(g)
                    && !is_no_break_before(next)))
        {
            last_break = Some((visible, end));
        }
    }
    (start < text.len()).then_some(WrappedLine {
        visible: start..text.len(),
        next: text.len(),
        blank: false,
    })
}

fn is_cjk_grapheme(g: &str) -> bool {
    g.chars().next().is_some_and(|ch| {
        matches!(
            ch as u32,
            0x3040..=0x30FF // Hiragana & Katakana
                | 0x3400..=0x4DBF // CJK Extension A
                | 0x4E00..=0x9FFF // CJK Unified Ideographs
                | 0xAC00..=0xD7AF // Hangul Syllables
                | 0xF900..=0xFAFF // CJK Compatibility Ideographs
                | 0x20000..=0x2FA1F // CJK Extensions B..F
        )
    })
}

fn is_no_break_before(g: &str) -> bool {
    matches!(
        g,
        "。" | "、"
            | "，"
            | "．"
            | "！"
            | "？"
            | "："
            | "；"
            | "）"
            | "】"
            | "」"
            | "』"
            | "》"
            | "〉"
            | "”"
            | "’"
            | "."
            | ","
            | "!"
            | "?"
            | ";"
            | ":"
            | ")"
            | "]"
    )
}

fn is_no_break_after(g: &str) -> bool {
    matches!(
        g,
        "（" | "【" | "「" | "『" | "《" | "〈" | "“" | "‘" | "(" | "["
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::epub::chapter::{CHAPTER_STREAM_VERSION, RunStyle, TableField, TableRow};

    fn anchor(path: &[u32]) -> NodeAnchor {
        NodeAnchor {
            element_path: path.to_vec(),
            id: None,
            text_step: None,
        }
    }

    fn plain_run(path: &[u32], text: &str) -> Run {
        Run {
            anchor: anchor(path),
            text: text.to_owned(),
            style: RunStyle::default(),
            link: None,
            is_note_ref: false,
        }
    }

    fn stream_of(blocks: Vec<Block>) -> ChapterStream {
        ChapterStream {
            version: CHAPTER_STREAM_VERSION,
            path: "OEBPS/ch1.xhtml".to_owned(),
            layout: FixedLayoutKind::Reflowable,
            blocks,
            notes: Vec::new(),
            ids: HashMap::new(),
            directions: HashMap::new(),
            package_steps: None,
            text_steps: HashMap::new(),
        }
    }

    #[test]
    fn window_rows_agree_with_full_layout_across_blocks_and_wrap_checkpoints() {
        let text = "Harbor tide cafe\u{301} \u{05d0}\u{05d1} 漢字 ".repeat(120);
        let chapter = stream_of(vec![
            Block {
                anchor: anchor(&[1, 2, 1]),
                kind: BlockKind::Paragraph {
                    runs: vec![plain_run(&[1, 2, 1], &text)],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 2]),
                kind: BlockKind::Paragraph {
                    runs: vec![plain_run(&[1, 2, 2], "The end.")],
                },
            },
        ]);
        let options = LayoutOptions::for_width(12);
        let full = ChapterLayout::layout_chapter(&chapter, options).unwrap();
        let index = ChapterRows::new(&chapter, 12, &|| Ok(())).unwrap();
        assert_eq!(index.len(), full.lines.len());
        for top in [0, 70, 150, index.len() - 1] {
            let window = index.window(&chapter, top, 19, &|| Ok(())).unwrap();
            assert_eq!(window.lines, full.lines[window.row_range.clone()]);
            let expected = full.first_visible_position(top).unwrap();
            assert_eq!(
                index
                    .row_for_position(&chapter, &expected, &|| Ok(()))
                    .unwrap(),
                full.line_for_position(&expected),
            );
        }
    }

    #[test]
    fn r6_text_continuation_without_an_opening_block_belongs_to_its_own_item() {
        let options = LayoutOptions::for_width(4);
        for opening in ["漢", "A"] {
            let xhtml = format!(
                "<html><body><ol><li>{opening}</li><li><blockquote><p>Quote</p></blockquote><p>B</p></li></ol></body></html>"
            );
            let chapter =
                super::super::parse_xhtml_chapter("list.xhtml", &xhtml, false, &Default::default())
                    .unwrap();
            let second = chapter.blocks.len() - 1;
            for view in [
                ChapterLayout::layout_chapter(&chapter, options)
                    .unwrap()
                    .lines,
                ChapterLayout::layout_block(&chapter, second, options).unwrap(),
            ] {
                let last = view
                    .iter()
                    .flat_map(|line| &line.spans)
                    .find(|span| span.text == "B")
                    .unwrap();
                assert_eq!(last.start_cell, 3, "{opening}");
            }
        }
    }

    #[test]
    fn r3_text_list_width() {
        let item = |continued, text| Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::ListItem {
                item: 1,
                ordered: true,
                number: Some(1),
                depth: 0,
                continued,
                runs: vec![plain_run(&[1, 2, 1], text)],
            },
        };
        let chapter = stream_of(vec![item(false, "漢"), item(true, "B")]);
        let view = ChapterLayout::layout_chapter(&chapter, LayoutOptions::for_width(4)).unwrap();
        let col = |s: &str| {
            view.lines
                .iter()
                .flat_map(|l| &l.spans)
                .find(|p| p.text == s)
                .unwrap()
                .start_cell
        };
        assert_eq!(col("漢"), col("B"));
    }

    #[test]
    fn r4_text_list_continuation_fits_a_wide_character() {
        let item = |continued, text| Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::ListItem {
                item: 1,
                ordered: true,
                number: Some(1),
                depth: 0,
                continued,
                runs: vec![plain_run(&[1, 2, 1], text)],
            },
        };
        let chapter = stream_of(vec![item(false, "A"), item(true, "漢")]);
        let view = ChapterLayout::layout_chapter(&chapter, LayoutOptions::for_width(4)).unwrap();
        let wide = view
            .lines
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.text == "漢")
            .unwrap();
        assert!(wide.start_cell + 2 <= 4);
    }

    #[test]
    fn an_overlong_list_marker_wraps_without_clipping_item_text() {
        let chapter = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::ListItem {
                item: 1,
                ordered: true,
                number: Some(10_000_000_000_000_000_000),
                depth: 0,
                continued: false,
                runs: vec![plain_run(&[1, 2, 1], "Tide")],
            },
        }]);
        let view = ChapterLayout::layout_chapter(&chapter, LayoutOptions::for_width(20)).unwrap();
        let text: String = view
            .lines
            .iter()
            .map(|line| line.plain_text().trim().to_owned())
            .collect();
        assert_eq!(text, "10000000000000000000.Tide");
        assert!(view.lines.iter().flat_map(|line| &line.spans).all(|span| {
            span.start_cell
                + span
                    .text
                    .graphemes(true)
                    .map(grapheme_cell_width)
                    .sum::<usize>()
                <= 20
        }));
    }

    #[test]
    fn window_paints_the_notices_on_an_empty_fixed_page() {
        let mut chapter = stream_of(Vec::new());
        chapter.layout = FixedLayoutKind::FixedText;
        let check = || Ok(());
        let rows = ChapterRows::new(&chapter, 76, &check).unwrap();
        let window = rows.window(&chapter, 0, 19, &check).unwrap();
        assert_eq!(window.row_range, 0..rows.len());
        assert_eq!(
            window.lines[0].plain_text(),
            "This page's original layout is not kept."
        );
        assert_eq!(
            window.lines[1].plain_text(),
            "This fixed-layout page contains no readable text."
        );
    }

    #[test]
    fn caption_offsets_skip_wrapped_alt_text() {
        let alt = "a".repeat(70);
        let xhtml = format!(
            "<html><body><figure><img src='cover.png' alt='{alt}'/><figcaption>At bay beacon</figcaption></figure><figure><img src='plate.png' alt='{alt}'/></figure></body></html>"
        );
        let chapter =
            super::super::parse_xhtml_chapter("captions.xhtml", &xhtml, false, &Default::default())
                .unwrap();
        let check = || Ok(());
        let rows = ChapterRows::new(&chapter, 76, &check).unwrap();
        for offset in [0, "At bay ".len()] {
            let pos = LogicalPosition {
                block_index: 0,
                anchor: chapter.blocks[0].anchor.clone(),
                byte_offset: offset,
            };
            let row = rows
                .row_for_position(&chapter, &pos, &check)
                .unwrap()
                .unwrap();
            let window = rows.window(&chapter, row, 1, &check).unwrap();
            assert_eq!(
                window.lines[row - window.row_range.start].plain_text(),
                "At bay beacon"
            );
        }

        let pos = LogicalPosition {
            block_index: 1,
            anchor: chapter.blocks[1].anchor.clone(),
            byte_offset: 0,
        };
        let row = rows
            .row_for_position(&chapter, &pos, &check)
            .unwrap()
            .unwrap();
        let window = rows.window(&chapter, row, 1, &check).unwrap();
        assert_eq!(
            window.lines[row - window.row_range.start].plain_text(),
            "[Image:"
        );
    }

    #[test]
    fn figure_reflow_keeps_the_visible_description_or_caption() {
        let chapter = super::super::parse_xhtml_chapter(
            "lighthouse.xhtml",
            "<html><body><p>Before the figure.</p><figure><img src='plate.png' alt='Lighthouse at the mouth of the bay'/><figcaption>At bay beacon</figcaption></figure></body></html>",
            false,
            &Default::default(),
        )
        .unwrap();
        let check = || Ok(());
        let old_rows = ChapterRows::new(&chapter, 20, &check).unwrap();
        let old = old_rows
            .window(&chapter, 0, old_rows.len(), &check)
            .unwrap();
        let new = ChapterRows::new(&chapter, 32, &check).unwrap();
        for (before, after) in [
            ("[Image: Lighthouse", "[Image: Lighthouse at the mouth"),
            ("bay]", "of the bay]"),
            ("At bay beacon", "At bay beacon"),
        ] {
            let top = old
                .lines
                .iter()
                .position(|line| line.plain_text() == before)
                .unwrap_or_else(|| panic!("missing line {before:?}"));
            let pos = old.first_visible_position(top).unwrap();
            let row = new.row_for_reflow(&chapter, &pos, &check).unwrap().unwrap();
            let window = new.window(&chapter, row, 1, &check).unwrap();
            assert_eq!(
                window.lines[row - window.row_range.start].plain_text(),
                after
            );
        }
    }

    #[test]
    fn measure_caps_at_76_for_80_and_120_and_uses_full_40_when_narrow() {
        assert_eq!(reading_measure(120), 76);
        assert_eq!(reading_measure(80), 76);
        assert_eq!(reading_measure(76), 76);
        assert_eq!(reading_measure(40), 40);

        let text = "We marked the waterline with a length of white cord and waited for the turn of the tide along the estuary bank before sunset.";
        let ch = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::Paragraph {
                runs: vec![plain_run(&[1, 2, 1], text)],
            },
        }]);

        let l120 = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(120)).unwrap();
        let l80 = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(80)).unwrap();
        let l40 = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(40)).unwrap();

        assert_eq!(l120.measure, 76);
        assert_eq!(l80.measure, 76);
        assert_eq!(l40.measure, 40);
        assert_eq!(l120.lines, l80.lines);
        assert!(l80.lines.len() >= 2);
        assert!(l40.lines.len() > l80.lines.len());
        for line in &l80.lines {
            assert!(
                line.max_cell() <= 76,
                "line exceeded 76 cells: {}",
                line.plain_text()
            );
        }
        for line in &l40.lines {
            assert!(
                line.max_cell() <= 40,
                "line exceeded 40 cells: {}",
                line.plain_text()
            );
        }
    }

    #[test]
    fn wraps_long_paragraph_and_overlong_word_at_grapheme_boundaries() {
        let overlong = "supercalifragilisticexpialidocious1234567890extra";
        let ch = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::Paragraph {
                runs: vec![plain_run(&[1, 2, 1], overlong)],
            },
        }]);
        let layout = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(20)).unwrap();
        assert_eq!(layout.lines.len(), 3);
        assert_eq!(layout.lines[0].plain_text().len(), 20);
        assert_eq!(layout.lines[1].plain_text().len(), 20);
        assert_eq!(layout.lines[2].plain_text().len(), overlong.len() - 40);
        let rejoined: String = layout.lines.iter().map(DisplayLine::plain_text).collect();
        assert_eq!(rejoined, overlong);
    }

    #[test]
    fn wraps_cjk_with_two_cell_widths_and_sensible_punctuation_breaks() {
        // Each CJK ideograph and fullwidth punctuation takes 2 cells.
        assert_eq!(grapheme_cell_width("漢"), 2);
        assert_eq!(grapheme_cell_width("。"), 2);
        assert_eq!(grapheme_cell_width("「"), 2);

        // 5 CJK chars (10 cells) + closing period `。` (2 cells) + more CJK at width 10:
        // `。` must not start line 2 alone; wrap should pull back before the char preceding `。`
        // or keep punctuation attached to its preceding character.
        let cjk = "天地玄黃宇宙。洪荒日月盈昃「辰宿」列張";
        let ch = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::Paragraph {
                runs: vec![plain_run(&[1, 2, 1], cjk)],
            },
        }]);
        let layout = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(12)).unwrap();
        assert!(layout.lines.len() >= 3);
        for line in &layout.lines {
            assert!(
                line.max_cell() <= 12,
                "CJK line overflowed: {}",
                line.plain_text()
            );
            let txt = line.plain_text();
            assert!(
                !txt.starts_with('。'),
                "closing punctuation started a line: {txt}"
            );
            assert!(
                !txt.starts_with('」'),
                "closing quote started a line: {txt}"
            );
            assert!(!txt.ends_with('「'), "opening quote ended a line: {txt}");
        }
        let rejoined: String = layout.lines.iter().map(DisplayLine::plain_text).collect();
        assert_eq!(rejoined, cjk);
    }

    #[test]
    fn never_splits_a_grapheme_across_a_style_change() {
        let emoji = "\u{1F469}\u{1F3FD}\u{200D}\u{1F52C}";
        let mut bold = plain_run(
            &[1, 2, 1],
            &format!("{}\u{1F469}\u{1F3FD}\u{200D}", "a".repeat(9)),
        );
        bold.style.strong = true;
        let mut italic = plain_run(&[1, 2, 1, 1], "\u{1F52C}");
        italic.style.emphasis = true;
        let ch = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::Paragraph {
                runs: vec![bold, italic],
            },
        }]);
        // The whole emoji is 2 cells and fits after nine letters in 11 cells.
        let layout = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(11)).unwrap();
        assert_eq!(layout.lines.len(), 1);
        assert_eq!(
            layout.lines[0].plain_text(),
            format!("{}{emoji}", "a".repeat(9))
        );
    }

    #[test]
    fn blank_verse_rows_count_every_source_byte() {
        let verse = |text: &str| VerseLine {
            indent: 0,
            runs: vec![plain_run(&[1, 2, 1], text)],
        };
        let ch = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::Preformatted {
                lines: vec![verse("A"), verse("\u{a0}\u{a0}"), verse("\u{e9}")],
            },
        }]);
        let layout = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(40)).unwrap();
        let offset = layout
            .lines
            .iter()
            .flat_map(|line| &line.cells)
            .find(|cell| cell.byte_offset() > 2)
            .map(|cell| cell.byte_offset());
        // "A\n" is 2 bytes; two no-break spaces and their newline are 5 more.
        assert_eq!(offset, Some(7));
    }

    #[test]
    fn a_table_notice_does_not_take_the_first_field_position() {
        let ch = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::Table(TableBlock {
                caption: None,
                rows: vec![TableRow {
                    fields: vec![TableField {
                        header: Some("Station".to_owned()),
                        value: "North Pier".to_owned(),
                    }],
                }],
                complex: true,
            }),
        }]);
        let layout = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(40)).unwrap();
        let line = layout
            .line_for_position(&LogicalPosition {
                block_index: 0,
                anchor: anchor(&[1, 2, 1]),
                byte_offset: 0,
            })
            .unwrap();
        assert!(layout.lines[line].plain_text().starts_with("Station"));
        // A notice on the top row must not leave the reader without a position.
        assert_eq!(
            layout.first_visible_position(0).map(|p| p.byte_offset),
            Some(0)
        );
    }

    #[test]
    fn never_splits_emoji_with_modifiers_or_combining_accent() {
        let emoji = "\u{1F469}\u{1F3FD}\u{200D}\u{1F52C}"; // 👩🏽‍🔬 (2 cells)
        let accented = "q\u{0301}"; // uncomposed combining acute (1 cell)
        assert_eq!(grapheme_cell_width(emoji), 2);
        assert_eq!(grapheme_cell_width(accented), 1);

        // Place emoji at cell 9..11 of a 10-cell line so it must move intact to line 2.
        let s1 = format!("{}{}", "a".repeat(9), emoji);
        let ch1 = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 1]),
            kind: BlockKind::Paragraph {
                runs: vec![plain_run(&[1, 2, 1], &s1)],
            },
        }]);
        let l1 = ChapterLayout::layout_chapter(&ch1, LayoutOptions::for_width(10)).unwrap();
        assert_eq!(l1.lines.len(), 2);
        assert_eq!(l1.lines[0].plain_text(), "a".repeat(9));
        assert_eq!(l1.lines[1].plain_text(), emoji);

        // Place combining accent at cell 10 of a 10-cell line -> fits intact; at cell 11 -> moves intact.
        let s2 = format!("{}{}", "b".repeat(10), accented);
        let ch2 = stream_of(vec![Block {
            anchor: anchor(&[1, 2, 2]),
            kind: BlockKind::Paragraph {
                runs: vec![plain_run(&[1, 2, 2], &s2)],
            },
        }]);
        let l2 = ChapterLayout::layout_chapter(&ch2, LayoutOptions::for_width(10)).unwrap();
        assert_eq!(l2.lines.len(), 2);
        assert_eq!(l2.lines[0].plain_text(), "b".repeat(10));
        assert_eq!(l2.lines[1].plain_text(), accented);
    }

    #[test]
    fn reorders_hebrew_and_arabic_mixed_with_latin_and_digits_per_line() {
        let hebrew_mixed = "שלום 123 world";
        let arabic_mixed = "مرحبا 456 text";
        let ch = stream_of(vec![
            Block {
                anchor: anchor(&[1, 2, 1]),
                kind: BlockKind::Paragraph {
                    runs: vec![plain_run(&[1, 2, 1], hebrew_mixed)],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 2]),
                kind: BlockKind::Paragraph {
                    runs: vec![plain_run(&[1, 2, 2], arabic_mixed)],
                },
            },
        ]);
        let layout = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(40)).unwrap();
        let heb_line = &layout.lines[0];
        assert!(heb_line.rtl, "Hebrew paragraph should be RTL");
        let vis_heb = heb_line.plain_text();
        // Latin and digits stay left-to-right, while Hebrew characters are visually reversed.
        assert!(vis_heb.contains("world"), "Latin run broken: {vis_heb}");
        assert!(vis_heb.contains("123"), "digits broken: {vis_heb}");
        assert!(
            vis_heb.contains("םולש"),
            "Hebrew run not visually reversed: {vis_heb}"
        );
        assert!(vis_heb.find("world").unwrap() < vis_heb.find("םולש").unwrap());

        // Reverse map on RTL line maps the rightmost Hebrew letter ('ש') back to logical offset 0.
        let first_char_cell = layout
            .cell_for_position(&LogicalPosition {
                block_index: 0,
                anchor: anchor(&[1, 2, 1]),
                byte_offset: 0,
            })
            .expect("logical offset 0 mapped");
        assert_eq!(first_char_cell.0, 0);
        assert!(
            first_char_cell.1 > 8,
            "first Hebrew letter should be near right end"
        );
        assert_eq!(
            layout
                .position_at(first_char_cell.0, first_char_cell.1)
                .unwrap()
                .byte_offset,
            0
        );

        let ara_line = &layout.lines[2];
        assert!(ara_line.rtl, "Arabic paragraph should be RTL");
        let vis_ara = ara_line.plain_text();
        assert!(
            vis_ara.contains("text"),
            "Arabic line Latin broken: {vis_ara}"
        );
        assert!(
            vis_ara.contains("456"),
            "Arabic line digits broken: {vis_ara}"
        );
    }

    #[test]
    fn long_rtl_paragraph_resolves_neutrals_within_its_bidi_context() {
        let width = 64;
        let boundary = 2 * BIDI_CHUNK_BYTES;
        let top = boundary / width;
        let dots = ".".repeat(30);
        let hebrew = "א".repeat(32);
        // The Latin text that resolves the dots lies outside the chunk overlap.
        let start = format!(
            "{}{}BC{hebrew}",
            "a".repeat(BIDI_CHUNK_BYTES),
            ".".repeat(BIDI_CHUNK_BYTES + dots.len())
        );
        for bytes in [32 * 1024, 32 * 1024 + 2] {
            let text = format!("{start}{}", "א".repeat((bytes - start.len()) / 2));
            assert_eq!(text.len(), bytes);
            let full = BidiInfo::new(&text, Some(Level::rtl()));
            let expected = full.reorder_line(&full.paragraphs[0], boundary..start.len());
            let path = &[1, 2, 1];
            let mut chapter = stream_of(vec![Block {
                anchor: anchor(path),
                kind: BlockKind::Paragraph {
                    runs: vec![plain_run(path, &text)],
                },
            }]);
            chapter
                .directions
                .insert(path.to_vec(), Direction::RightToLeft);
            let check = || Ok(());
            let rows = ChapterRows::new(&chapter, width, &check).unwrap();
            let window = rows.window(&chapter, top, 1, &check).unwrap();
            let line = &window.lines[top - window.row_range.start];
            assert_eq!(line.first_logical_offset, Some(boundary));
            assert!(line.rtl);
            assert_eq!(line.plain_text(), expected, "{bytes} paragraph bytes");
        }
    }

    #[test]
    fn long_rtl_paragraph_uses_strong_text_after_the_bidi_chunk() {
        let width = 64;
        let boundary = 2 * BIDI_CHUNK_BYTES;
        let text = format!(
            "{}{}BC{}DE",
            "a".repeat(boundary),
            "א".repeat(32),
            ".".repeat(2 * BIDI_CHUNK_BYTES)
        );
        let path = &[1, 2, 1];
        let mut chapter = stream_of(vec![Block {
            anchor: anchor(path),
            kind: BlockKind::Paragraph {
                runs: vec![plain_run(path, &text)],
            },
        }]);
        chapter
            .directions
            .insert(path.to_vec(), Direction::RightToLeft);
        let full = BidiInfo::new(&text, Some(Level::rtl()));
        let end = boundary + 2 * 32 + (width - 32);
        let expected = full.reorder_line(&full.paragraphs[0], boundary..end);
        let check = || Ok(());
        let rows = ChapterRows::new(&chapter, width, &check).unwrap();
        let top = boundary / width;
        let window = rows.window(&chapter, top, 1, &check).unwrap();
        let line = &window.lines[top - window.row_range.start];
        assert_eq!(line.first_logical_offset, Some(boundary));
        assert_eq!(line.plain_text(), expected);
    }

    #[test]
    fn lays_out_headings_nested_lists_blockquotes_verse_table_figure_and_links() {
        let link_target = LinkTarget {
            path: "OEBPS/ch2.xhtml".to_owned(),
            fragment: Some("sec-2".to_owned()),
        };
        let note_target = LinkTarget {
            path: "OEBPS/ch1.xhtml".to_owned(),
            fragment: Some("fn-1".to_owned()),
        };
        let ch = stream_of(vec![
            Block {
                anchor: anchor(&[1, 2, 1]),
                kind: BlockKind::Heading {
                    level: 1,
                    runs: vec![plain_run(&[1, 2, 1], "Estuary Notes")],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 2]),
                kind: BlockKind::Paragraph {
                    runs: vec![
                        plain_run(&[1, 2, 2], "See "),
                        Run {
                            anchor: anchor(&[1, 2, 2, 1]),
                            text: "chapter two".to_owned(),
                            style: RunStyle::default(),
                            link: Some(link_target.clone()),
                            is_note_ref: false,
                        },
                        Run {
                            anchor: anchor(&[1, 2, 2, 2]),
                            text: "[1]".to_owned(),
                            style: RunStyle::default(),
                            link: Some(note_target.clone()),
                            is_note_ref: true,
                        },
                    ],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 3, 1]),
                kind: BlockKind::ListItem {
                    item: 1,
                    ordered: true,
                    number: Some(1),
                    depth: 0,
                    continued: false,
                    runs: vec![plain_run(&[1, 2, 3, 1], "Outer item")],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 3, 1, 1, 1]),
                kind: BlockKind::ListItem {
                    item: 1,
                    ordered: false,
                    number: None,
                    depth: 1,
                    continued: false,
                    runs: vec![plain_run(&[1, 2, 3, 1, 1, 1], "Nested bullet")],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 4]),
                kind: BlockKind::BlockQuote {
                    depth: 1,
                    runs: vec![plain_run(&[1, 2, 4], "Quoted field log.")],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 5]),
                kind: BlockKind::Preformatted {
                    lines: vec![
                        VerseLine {
                            indent: 2,
                            runs: vec![plain_run(
                                &[1, 2, 5],
                                "A long verse line that wraps onto a hanging continuation line cleanly",
                            )],
                        },
                        VerseLine {
                            indent: 0,
                            runs: Vec::new(),
                        },
                        VerseLine {
                            indent: 4,
                            runs: vec![plain_run(&[1, 2, 5], "Second stanza indented.")],
                        },
                    ],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 6]),
                kind: BlockKind::Table(TableBlock {
                    caption: Some("Tide table".to_owned()),
                    rows: vec![TableRow {
                        fields: vec![
                            TableField {
                                header: Some("Station".to_owned()),
                                value: "North Pier".to_owned(),
                            },
                            TableField {
                                header: Some("Depth".to_owned()),
                                value: "2.4 m".to_owned(),
                            },
                        ],
                    }],
                    complex: true,
                }),
            },
            Block {
                anchor: anchor(&[1, 2, 7]),
                kind: BlockKind::Figure(FigureBlock {
                    figure_id: "fig-1".to_owned(),
                    image_path: Some("OEBPS/img/west.png".to_owned()),
                    caption: vec![plain_run(&[1, 2, 7, 2], "Figure 1. West bank.")],
                    alt: Some("West bank at low tide".to_owned()),
                }),
            },
        ]);

        let layout = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(40)).unwrap();

        // Heading is bold on its own line.
        assert!(layout.lines[0].spans[0].style.bold);
        assert_eq!(layout.lines[0].plain_text(), "Estuary Notes");

        // Link underlined with preserved target; note ref marked with preserved target.
        let p_line = layout
            .lines
            .iter()
            .find(|l| l.block_index == 1 && l.kind == DisplayLineKind::Text)
            .unwrap();
        let link_span = p_line
            .spans
            .iter()
            .find(|s| s.text == "chapter two")
            .unwrap();
        assert!(link_span.style.underline);
        assert_eq!(link_span.link.as_deref(), Some(&link_target));
        let note_span = p_line.spans.iter().find(|s| s.text == "[1]").unwrap();
        assert!(note_span.style.is_note_ref);
        assert_eq!(note_span.link.as_deref(), Some(&note_target));

        // Nested lists preserve numbers and deeper indent.
        let outer = layout
            .lines
            .iter()
            .find(|l| l.block_index == 2 && l.kind == DisplayLineKind::Text)
            .unwrap();
        let nested = layout
            .lines
            .iter()
            .find(|l| l.block_index == 3 && l.kind == DisplayLineKind::Text)
            .unwrap();
        assert!(outer.plain_text().starts_with("1. "));
        assert!(nested.plain_text().starts_with("• "));
        assert!(nested.indent > outer.indent);

        // Block quote carries gutter prefix.
        let bq = layout
            .lines
            .iter()
            .find(|l| l.block_index == 4 && l.kind == DisplayLineKind::Text)
            .unwrap();
        assert!(bq.plain_text().starts_with("│ "));

        // Verse keeps indent, wraps overlong line with deeper continuation indent, and preserves stanza break.
        let verse_lines: Vec<_> = layout.lines.iter().filter(|l| l.block_index == 5).collect();
        let v_first = verse_lines
            .iter()
            .find(|l| l.kind == DisplayLineKind::Text)
            .unwrap();
        let v_cont = verse_lines.iter().find(|l| l.is_continuation).unwrap();
        assert_eq!(v_first.indent, 2);
        assert!(v_cont.indent > v_first.indent);
        assert!(verse_lines.iter().any(|l| l.kind == DisplayLineKind::Blank));
        assert!(
            verse_lines
                .iter()
                .any(|l| l.indent == 4 && l.plain_text() == "Second stanza indented.")
        );

        // Table shows complex notice, bold caption, and labelled fields.
        let table_texts: Vec<String> = layout
            .lines
            .iter()
            .filter(|l| l.block_index == 6 && l.kind == DisplayLineKind::Text)
            .map(DisplayLine::plain_text)
            .collect();
        assert!(table_texts.iter().any(|t| t == "Table shown as text"));
        assert!(table_texts.iter().any(|t| t == "Tide table"));
        assert!(table_texts.iter().any(|t| t == "Station: North Pier"));
        assert!(table_texts.iter().any(|t| t == "Depth: 2.4 m"));

        // Figure reserves box with figure_id and emits caption as live text.
        assert_eq!(layout.figures.len(), 1);
        assert_eq!(layout.figures[0].figure_id, "fig-1");
        assert_eq!(layout.figures[0].height, DEFAULT_FIGURE_BOX_HEIGHT);
        assert_eq!(layout.figures[0].width, 40);
        assert!(
            layout
                .lines
                .iter()
                .any(|l| l.block_index == 7 && l.plain_text() == "Figure 1. West bank.")
        );
    }

    #[test]
    fn reverse_map_round_trips_every_cell_and_reflow_80_to_40_keeps_first_visible() {
        let ch = stream_of(vec![
            Block {
                anchor: anchor(&[1, 2, 1]),
                kind: BlockKind::Paragraph {
                    runs: vec![plain_run(
                        &[1, 2, 1],
                        "First paragraph with 漢字 wide glyphs and ordinary English words to wrap across lines.",
                    )],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 2]),
                kind: BlockKind::Paragraph {
                    runs: vec![plain_run(
                        &[1, 2, 2],
                        "Second paragraph starts after the break and continues with enough prose to span several lines at both widths.",
                    )],
                },
            },
        ]);

        let layout80 = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(80)).unwrap();
        // Every cell mapping in layout80 round-trips: (line, cell) -> logical -> (line, start_cell).
        for (line_idx, line) in layout80.lines.iter().enumerate() {
            for mapping in &line.cells {
                for offset in 0..mapping.cell_width() {
                    let col = mapping.start_cell() + offset;
                    let resolved = layout80
                        .position_at(line_idx, col)
                        .expect("cell must resolve to logical position");
                    assert_eq!(resolved, line.logical_position(mapping));
                    let (fwd_line, fwd_col) = layout80
                        .cell_for_position(&resolved)
                        .expect("logical position must map back to cell");
                    assert_eq!(fwd_line, line_idx);
                    assert_eq!(fwd_col, mapping.start_cell());
                }
            }
        }

        // Reflow from width 80 to width 40 keeps the exact first visible logical position.
        let top_at_80 = 3; // inside second paragraph
        let first_vis = layout80
            .first_visible_position(top_at_80)
            .expect("first visible logical position at line 3");
        let (layout40, new_top) =
            ChapterLayout::reflow_around(&ch, &first_vis, LayoutOptions::for_width(40)).unwrap();
        let line_after = &layout40.lines[new_top];
        assert_eq!(line_after.block_index, first_vis.block_index);
        assert!(
            line_after
                .cells
                .iter()
                .any(|m| m.byte_offset() == first_vis.byte_offset),
            "reflowed top line must contain the anchored first visible logical position"
        );
    }

    #[test]
    fn supports_lazy_block_window_and_enforces_layout_memory_budget() {
        let blocks: Vec<Block> = (0..10)
            .map(|i| Block {
                anchor: anchor(&[1, 2, i as u32 + 1]),
                kind: BlockKind::Paragraph {
                    runs: vec![plain_run(
                        &[1, 2, i as u32 + 1],
                        &format!("Block {i} text."),
                    )],
                },
            })
            .collect();
        let ch = stream_of(blocks);

        // Lazy window lays out only blocks 3..6.
        let window =
            ChapterLayout::layout_block_range(&ch, 3..6, LayoutOptions::for_width(80)).unwrap();
        assert_eq!(window.block_range, 3..6);
        assert!(window.lines.iter().all(|l| (3..6).contains(&l.block_index)));
        assert_eq!(window.lines[0].plain_text(), "Block 3 text.");

        // Tight memory budget triggers LimitKind::LayoutMemoryBytes.
        let mut tight = LayoutOptions::for_width(80);
        tight.max_memory_bytes = 256;
        let err = ChapterLayout::layout_chapter(&ch, tight).unwrap_err();
        assert_eq!(err, EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes));
    }

    #[test]
    fn rc36_cr214_021_figure_caption_and_description_distinguished_by_anchor() {
        let fig_anchor = anchor(&[1, 2, 1]);
        let cap_anchor = anchor(&[1, 2, 1, 2]);
        let ch = stream_of(vec![Block {
            anchor: fig_anchor,
            kind: BlockKind::Figure(crate::epub::chapter::FigureBlock {
                figure_id: "fig1".into(),
                image_path: None,
                alt: Some("Map".into()),
                caption: vec![plain_run(&[1, 2, 1, 2], "Coast")],
            }),
        }]);
        let mut opts = LayoutOptions::for_width(80);
        opts.default_figure_height = 0;
        let layout = ChapterLayout::layout_chapter(&ch, opts).unwrap();
        let cap_pos = LogicalPosition {
            block_index: 0,
            anchor: cap_anchor,
            byte_offset: 0,
        };
        let cap_line_idx = layout.line_for_position(&cap_pos).expect("caption line");
        assert_eq!(
            layout.lines[cap_line_idx].plain_text(),
            "Coast",
            "line_for_position resolved caption to description line"
        );
        let (cell_line_idx, _col) = layout.cell_for_position(&cap_pos).expect("caption cell");
        assert_eq!(
            layout.lines[cell_line_idx].plain_text(),
            "Coast",
            "cell_for_position resolved caption to description line"
        );
    }
}
