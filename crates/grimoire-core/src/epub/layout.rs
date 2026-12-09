//! Pure layout projection from a [`ChapterStream`] into display lines for a given cell width.
//!
//! No terminal, no Ratatui widgets, no filesystem access. Uses the same `unicode-width` 0.2.2
//! `UnicodeWidthStr::width` policy as `wros-graphics/src/unifont.rs` (`symbol.width().clamp(1, 2)`
//! for visible cells, `0` for zero-width control/format clusters) and resolves paragraph-level
//! and per-line bidirectional visual order with `unicode-bidi`.

use std::ops::Range;

use unicode_bidi::{BidiInfo, Level};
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
    pub link: Option<LinkTarget>,
}

/// Reverse-map entry linking a visual cell span on a line back to its logical position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellMapping {
    /// 0-based starting visual cell column.
    pub start_cell: usize,
    /// Number of cells occupied (1 or 2).
    pub cell_width: usize,
    /// Source logical position in the chapter stream.
    pub logical: LogicalPosition,
}

/// Reserved rectangle for a figure or single-picture fixed page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigureBox {
    pub figure_id: String,
    pub image_path: Option<String>,
    pub alt: Option<String>,
    pub block_index: usize,
    pub anchor: NodeAnchor,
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
    pub anchor: NodeAnchor,
    pub kind: DisplayLineKind,
    /// Leading indent in cells.
    pub indent: usize,
    /// True when this line is a wrapped continuation of a verse/preformatted line.
    pub is_continuation: bool,
    /// True when the line's paragraph base direction is right-to-left.
    pub rtl: bool,
    pub spans: Vec<DisplaySpan>,
    pub cells: Vec<CellMapping>,
    /// Earliest logical byte offset represented on this line.
    pub first_logical_offset: Option<usize>,
}

impl DisplayLine {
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
        let measure = reading_measure(options.pane_width);
        let clamped_start = block_range.start.min(chapter.blocks.len());
        let clamped_end = block_range.end.min(chapter.blocks.len()).max(clamped_start);
        let range = clamped_start..clamped_end;

        let mut builder = LayoutBuilder::new(measure, options);

        // Fixed-layout header or single-picture page when starting at block 0.
        if range.start == 0 {
            match &chapter.layout {
                FixedLayoutKind::Reflowable => {}
                FixedLayoutKind::SinglePicturePage { .. }
                    if let Some(Block {
                        kind: BlockKind::Figure(fig),
                        anchor,
                    }) = chapter.blocks.first() =>
                {
                    builder.emit_figure(0, anchor, fig)?;
                    return Ok(builder.finish(range));
                }
                _ => {
                    let root_anchor = NodeAnchor {
                        element_path: vec![1],
                        id: None,
                        text_step: None,
                    };
                    builder.emit_notice(
                        0,
                        &root_anchor,
                        "This page's original layout is not kept.",
                        false,
                    )?;
                    if chapter.blocks.is_empty() {
                        builder.emit_notice(
                            0,
                            &root_anchor,
                            "This fixed-layout page contains no readable text.",
                            true,
                        )?;
                    }
                    builder.emit_blank(0, &root_anchor)?;
                }
            }
        }

        for (idx_in_range, block_index) in range.clone().enumerate() {
            let block = &chapter.blocks[block_index];
            builder.direction = (1..=block.anchor.element_path.len())
                .rev()
                .find_map(|length| chapter.directions.get(&block.anchor.element_path[..length]))
                .and_then(|direction| match direction {
                    Direction::Auto => None,
                    Direction::LeftToRight => Some(Level::ltr()),
                    Direction::RightToLeft => Some(Level::rtl()),
                });
            if idx_in_range > 0 {
                let prev = &chapter.blocks[block_index - 1];
                if needs_blank_line_between(prev, block) {
                    builder.emit_blank(block_index, &block.anchor)?;
                }
            }
            builder.emit_block(block_index, block)?;
        }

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
    pub fn position_at(&self, line_index: usize, cell: usize) -> Option<&LogicalPosition> {
        let line = self.lines.get(line_index)?;
        for mapping in &line.cells {
            if cell >= mapping.start_cell && cell < mapping.start_cell + mapping.cell_width {
                return Some(&mapping.logical);
            }
        }
        None
    }

    /// Return the first visible [`LogicalPosition`] at or after `top_line` (for resize reflow).
    pub fn first_visible_position(&self, top_line: usize) -> Option<LogicalPosition> {
        for (index, line) in self.lines.iter().enumerate().skip(top_line) {
            if let Some(min_cell) = line
                .cells
                .iter()
                .min_by_key(|m| (m.logical.block_index, m.logical.byte_offset))
            {
                return Some(min_cell.logical.clone());
            }
            if matches!(line.kind, DisplayLineKind::FigurePlaceholder { .. })
                || self
                    .figures
                    .binary_search_by_key(&index, |fig| fig.start_line)
                    .is_ok()
            {
                return Some(LogicalPosition {
                    block_index: line.block_index,
                    anchor: line.anchor.clone(),
                    byte_offset: 0,
                });
            }
        }
        None
    }

    /// Forward map: find the display line index containing `pos`.
    pub fn line_for_position(&self, pos: &LogicalPosition) -> Option<usize> {
        if pos.byte_offset == 0
            && let Some(figure) = self
                .figures
                .iter()
                .find(|figure| figure.block_index == pos.block_index && figure.anchor == pos.anchor)
        {
            return Some(figure.start_line);
        }
        // Exact cell match first.
        for (line_idx, line) in self.lines.iter().enumerate() {
            if line.block_index != pos.block_index {
                continue;
            }
            if line
                .cells
                .iter()
                .any(|m| m.logical.byte_offset == pos.byte_offset)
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
        let row_bytes = std::mem::size_of::<DisplayLine>()
            + figure.figure_id.len()
            + figure.anchor.element_path.len() * std::mem::size_of::<u32>()
            + figure.anchor.id.as_ref().map_or(0, String::len);
        let cost = self.estimated_bytes.saturating_sub(old * row_bytes) + height * row_bytes;
        if height > old && cost > budget {
            return;
        }
        if height > old && self.lines.try_reserve(height - old).is_err() {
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
                first_logical_offset: None,
            }),
        );
        figure.height = height;
        self.estimated_bytes = cost;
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
                .find(|m| m.logical.byte_offset == pos.byte_offset)
            {
                return Some((line_idx, m.start_cell));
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
    !matches!(
        (&prev.kind, &next.kind),
        (BlockKind::ListItem { .. }, BlockKind::ListItem { .. })
    )
}

struct GraphemeUnit<'a> {
    text: &'a str,
    byte_start: usize,
    cell_width: usize,
    style: SpanStyle,
    link: Option<&'a LinkTarget>,
    anchor: &'a NodeAnchor,
    is_space: bool,
    is_newline: bool,
}

struct LayoutBuilder {
    measure: usize,
    options: LayoutOptions,
    lines: Vec<DisplayLine>,
    figures: Vec<FigureBox>,
    estimated_bytes: usize,
    direction: Option<Level>,
}

impl LayoutBuilder {
    fn new(measure: usize, options: LayoutOptions) -> Self {
        Self {
            measure,
            options,
            lines: Vec::new(),
            figures: Vec::new(),
            estimated_bytes: 0,
            direction: None,
        }
    }

    fn charge(&mut self, bytes: usize) -> Result<(), EpubError> {
        self.estimated_bytes = self
            .estimated_bytes
            .checked_add(bytes)
            .ok_or(EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes))?;
        if self.estimated_bytes > self.options.max_memory_bytes {
            return Err(EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes));
        }
        Ok(())
    }

    fn push_line(&mut self, line: DisplayLine) -> Result<(), EpubError> {
        let mut cost = std::mem::size_of::<DisplayLine>()
            + line.anchor.element_path.len() * std::mem::size_of::<u32>()
            + line.anchor.id.as_ref().map_or(0, String::len);
        for span in &line.spans {
            cost += std::mem::size_of::<DisplaySpan>() + span.text.len();
            if let Some(link) = &span.link {
                cost += link.path.len() + link.fragment.as_ref().map_or(0, String::len);
            }
        }
        for cell in &line.cells {
            cost += std::mem::size_of::<CellMapping>()
                + cell.logical.anchor.element_path.len() * std::mem::size_of::<u32>()
                + cell.logical.anchor.id.as_ref().map_or(0, String::len);
        }
        if let DisplayLineKind::FigurePlaceholder { figure_id, .. } = &line.kind {
            cost += figure_id.len();
        }
        self.charge(cost)?;
        self.lines.push(line);
        Ok(())
    }

    fn emit_blank(&mut self, block_index: usize, anchor: &NodeAnchor) -> Result<(), EpubError> {
        self.push_line(DisplayLine {
            block_index,
            anchor: anchor.clone(),
            kind: DisplayLineKind::Blank,
            indent: 0,
            is_continuation: false,
            rtl: false,
            spans: Vec::new(),
            cells: Vec::new(),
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
        let first = self.lines.len();
        self.emit_wrapped_runs(block_index, anchor, &[run], 0, 0, None, style_override, 0)?;
        if !mapped {
            for line in &mut self.lines[first..] {
                line.cells.clear();
            }
        }
        Ok(())
    }

    fn emit_block(&mut self, block_index: usize, block: &Block) -> Result<(), EpubError> {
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
                runs,
            } => {
                let base_indent = (depth.min(&6) * 2).min(self.measure.saturating_sub(4));
                let marker = if *ordered {
                    format!("{}. ", number.unwrap_or(1))
                } else {
                    "• ".to_owned()
                };
                let marker_w: usize = marker.graphemes(true).map(grapheme_cell_width).sum();
                let cont_indent = (base_indent + marker_w).min(self.measure.saturating_sub(2));
                self.emit_wrapped_runs(
                    block_index,
                    &block.anchor,
                    runs,
                    base_indent,
                    cont_indent,
                    Some((marker, SpanStyle::default())),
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
            if row_idx > 0 {
                self.emit_blank(block_index, anchor)?;
            }
            for field in &row.fields {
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
        let start_line = self.lines.len();
        let fig_box = FigureBox {
            figure_id: fig.figure_id.clone(),
            image_path: fig.image_path.clone(),
            alt: fig.alt.clone(),
            block_index,
            anchor: anchor.clone(),
            start_line,
            height,
            width: self.measure,
        };
        let box_cost = std::mem::size_of::<FigureBox>()
            + fig_box.figure_id.len()
            + fig_box.image_path.as_ref().map_or(0, String::len)
            + fig_box.alt.as_ref().map_or(0, String::len);
        self.charge(box_cost)?;
        self.figures.push(fig_box);

        for row in 0..height {
            self.push_line(DisplayLine {
                block_index,
                anchor: anchor.clone(),
                kind: DisplayLineKind::FigurePlaceholder {
                    figure_id: fig.figure_id.clone(),
                    row,
                },
                indent: 0,
                is_continuation: false,
                rtl: false,
                spans: Vec::new(),
                cells: Vec::new(),
                first_logical_offset: None,
            })?;
        }

        let caption: String = fig.caption.iter().map(|run| run.text.as_str()).collect();
        if height == 0
            && (fig.alt.as_deref().is_some_and(|alt| alt != caption) || caption.is_empty())
        {
            let text = match fig.alt.as_deref() {
                Some(alt) => format!("[Image: {alt}]"),
                None => "[Image]".into(),
            };
            self.emit_notice(block_index, anchor, &text, true)?;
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
        let start_idx = self.lines.len();
        self.emit_wrapped_runs(
            block_index,
            anchor,
            runs,
            prefix_width,
            prefix_width,
            None,
            base_style,
            0,
        )?;
        for line in &mut self.lines[start_idx..] {
            if line.kind == DisplayLineKind::Text {
                line.spans.insert(
                    0,
                    DisplaySpan {
                        start_cell: 0,
                        cell_width: prefix_width,
                        text: prefix.to_owned(),
                        style: SpanStyle::default(),
                        link: None,
                    },
                );
            }
        }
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
        let mut logical_text = String::new();
        let mut units = Vec::new();
        let max_units = (4 * 1024 * 1024) / size_of::<GraphemeUnit<'_>>();

        // Segment the combined text, so a style change inside a grapheme cannot
        // make a wrap point there. A grapheme takes the style, link and anchor
        // of the run it starts in.
        let mut run_starts = Vec::with_capacity(runs.len());
        for run in runs {
            run_starts.push(logical_text.len());
            logical_text.push_str(&run.text);
        }
        let mut run_index = 0;
        for (byte_start, g) in logical_text.grapheme_indices(true) {
            if units.len() >= max_units {
                return Err(EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes));
            }
            while run_index + 1 < runs.len() && run_starts[run_index + 1] <= byte_start {
                run_index += 1;
            }
            let run = &runs[run_index];
            let style = SpanStyle {
                bold: base_style.bold || run.style.strong,
                italic: base_style.italic || run.style.emphasis,
                underline: base_style.underline || run.link.is_some(),
                is_note_ref: base_style.is_note_ref || run.is_note_ref,
                is_notice: base_style.is_notice,
            };
            let is_newline = g == "\n" || g == "\r\n";
            let is_space = !is_newline && g.chars().all(char::is_whitespace);
            let cell_width = if is_newline {
                0
            } else {
                grapheme_cell_width(g)
            };
            units.push(GraphemeUnit {
                text: g,
                byte_start,
                cell_width,
                style,
                link: run.link.as_ref(),
                anchor: &run.anchor,
                is_space,
                is_newline,
            });
        }

        if units.is_empty() {
            return Ok(0);
        }

        // Paragraph-level bidi analysis (UAX #9) on the full logical text of this block/line.
        let bidi_info = (self.direction.is_some_and(|level| level.is_rtl())
            || !logical_text.is_ascii())
        .then(|| BidiInfo::new(&logical_text, self.direction))
        .filter(BidiInfo::has_rtl);

        // Split units by explicit hard newlines (`\n`), then wrap each segment.
        let mut seg_start = 0usize;
        let mut emitted_any = false;
        let mut prefix_slot = first_prefix;

        while seg_start <= units.len() {
            let mut seg_end = seg_start;
            while seg_end < units.len() && !units[seg_end].is_newline {
                seg_end += 1;
            }
            let segment = &units[seg_start..seg_end];
            if segment.is_empty() {
                if seg_end < units.len() {
                    self.emit_blank(block_index, block_anchor)?;
                    emitted_any = true;
                }
            } else {
                let mut pos = 0usize;
                while pos < segment.len() {
                    let is_first_line = !emitted_any;
                    let prefix_info = if is_first_line {
                        prefix_slot.take()
                    } else {
                        None
                    };
                    let prefix_w = prefix_info
                        .as_ref()
                        .map_or(0, |(t, _)| t.graphemes(true).map(grapheme_cell_width).sum());
                    let indent = if is_first_line {
                        first_indent
                    } else {
                        cont_indent
                    };
                    let content_start_col = (indent + prefix_w).min(self.measure.saturating_sub(1));
                    let avail = self.measure.saturating_sub(content_start_col).max(1);

                    // Skip leading break spaces on wrapped continuation lines.
                    if !is_first_line && !mark_continuations {
                        while pos < segment.len() && segment[pos].is_space {
                            pos += 1;
                        }
                        if pos >= segment.len() {
                            break;
                        }
                    }

                    let next_pos = find_wrap_end(segment, pos, avail);
                    // Trim trailing spaces at the wrap break (keep them if it's the whole line).
                    let mut vis_end = next_pos;
                    if next_pos < segment.len() {
                        while vis_end > pos + 1 && segment[vis_end - 1].is_space {
                            vis_end -= 1;
                        }
                    }

                    let line_slice = &segment[pos..vis_end];
                    // Charge the cell mappings before building them: each one
                    // clones its anchor, id included.
                    let projected: usize = line_slice
                        .iter()
                        .filter(|unit| unit.cell_width > 0)
                        .map(|unit| {
                            std::mem::size_of::<CellMapping>()
                                + unit.anchor.element_path.len() * std::mem::size_of::<u32>()
                                + unit.anchor.id.as_ref().map_or(0, String::len)
                        })
                        .sum();
                    if self.estimated_bytes.saturating_add(projected)
                        > self.options.max_memory_bytes
                    {
                        return Err(EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes));
                    }
                    let display_line = build_display_line(
                        block_index,
                        block_anchor,
                        line_slice,
                        bidi_info.as_ref(),
                        indent,
                        prefix_info,
                        base_byte_offset,
                        mark_continuations && !is_first_line,
                    );
                    self.push_line(display_line)?;
                    emitted_any = true;
                    pos = next_pos;
                }
            }
            if seg_end >= units.len() {
                break;
            }
            seg_start = seg_end + 1;
        }

        Ok(logical_text.len())
    }

    fn finish(self, block_range: Range<usize>) -> ChapterLayout {
        ChapterLayout {
            measure: self.measure,
            block_range,
            lines: self.lines,
            figures: self.figures,
            estimated_bytes: self.estimated_bytes,
        }
    }
}

/// Find the exclusive end index in `units` starting at `start` that fits within `avail` cells.
///
/// Prefers word/space boundaries, hyphen breaks, and CJK grapheme boundaries that respect
/// opening/closing punctuation. Falls back to breaking on a grapheme boundary for tokens
/// wider than `avail`, always advancing by at least one grapheme.
fn find_wrap_end(units: &[GraphemeUnit], start: usize, avail: usize) -> usize {
    let mut width = 0usize;
    let mut i = start;
    let mut last_break: Option<usize> = None;

    while i < units.len() {
        let w = units[i].cell_width;
        if width + w > avail {
            // If a single grapheme overflows an empty line (e.g., 2-cell wide char in 1-cell pane),
            // place it anyway to guarantee progress without splitting the grapheme.
            if i == start {
                return start + 1;
            }
            if let Some(brk) = last_break {
                return brk;
            }
            return i;
        }
        width += w;
        i += 1;

        if i < units.len() && can_break_between(&units[i - 1], &units[i]) {
            last_break = Some(i);
        }
    }
    units.len()
}

fn can_break_between(left: &GraphemeUnit, right: &GraphemeUnit) -> bool {
    if left.is_space {
        return true;
    }
    if left.text == "-" && !right.is_space {
        return true;
    }
    if is_no_break_after(left.text) || is_no_break_before(right.text) {
        return false;
    }
    is_cjk_grapheme(left.text) || is_cjk_grapheme(right.text)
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

#[allow(clippy::too_many_arguments)]
fn build_display_line(
    block_index: usize,
    block_anchor: &NodeAnchor,
    line_units: &[GraphemeUnit],
    bidi_info: Option<&BidiInfo<'_>>,
    indent: usize,
    prefix: Option<(String, SpanStyle)>,
    base_byte_offset: usize,
    is_continuation: bool,
) -> DisplayLine {
    let mut spans: Vec<DisplaySpan> = Vec::new();
    let mut cells: Vec<CellMapping> = Vec::new();
    let mut col = indent;

    if let Some((prefix_text, prefix_style)) = prefix {
        let w: usize = prefix_text.graphemes(true).map(grapheme_cell_width).sum();
        if w > 0 {
            spans.push(DisplaySpan {
                start_cell: col,
                cell_width: w,
                text: prefix_text,
                style: prefix_style,
                link: None,
            });
            col += w;
        }
    }

    if line_units.is_empty() {
        return DisplayLine {
            block_index,
            anchor: block_anchor.clone(),
            kind: DisplayLineKind::Text,
            indent,
            is_continuation,
            rtl: false,
            spans,
            cells,
            first_logical_offset: None,
        };
    }

    let line_byte_start = line_units[0].byte_start;
    let first_logical_offset = Some(base_byte_offset + line_byte_start);
    let mut para_rtl = false;
    let mut levels = Vec::new();
    if let Some(bidi) = bidi_info {
        let index = bidi
            .paragraphs
            .partition_point(|p| p.range.end <= line_byte_start);
        if let Some(para) = bidi.paragraphs.get(index) {
            para_rtl = para.level.is_rtl();
            levels.extend(line_units.iter().map(|unit| bidi.levels[unit.byte_start]));
            for (level, _) in levels
                .iter_mut()
                .zip(line_units)
                .rev()
                .take_while(|(_, u)| u.is_space)
            {
                *level = para.level;
            }
        }
    }
    let visual_order = if levels.is_empty() {
        (0..line_units.len()).collect()
    } else {
        BidiInfo::reorder_visual(&levels)
    };

    for index in visual_order {
        let unit = &line_units[index];
        let text = if levels.get(index).is_some_and(|level| level.is_rtl()) {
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
        if w > 0 {
            cells.push(CellMapping {
                start_cell: col,
                cell_width: w,
                logical: LogicalPosition {
                    block_index,
                    anchor: unit.anchor.clone(),
                    byte_offset: base_byte_offset + unit.byte_start,
                },
            });
        }

        if let Some(last) = spans.last_mut()
            && last.start_cell + last.cell_width == col
            && last.style == unit.style
            && last.link.as_ref() == unit.link
        {
            last.text.push_str(text);
            last.cell_width += w;
        } else {
            spans.push(DisplaySpan {
                start_cell: col,
                cell_width: w,
                text: text.into(),
                style: unit.style,
                link: unit.link.cloned(),
            });
        }
        col += w;
    }

    DisplayLine {
        block_index,
        anchor: block_anchor.clone(),
        kind: DisplayLineKind::Text,
        indent,
        is_continuation,
        rtl: para_rtl,
        spans,
        cells,
        first_logical_offset,
    }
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
            .find(|cell| cell.logical.byte_offset > 2)
            .map(|cell| cell.logical.byte_offset);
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
                    ordered: true,
                    number: Some(1),
                    depth: 0,
                    runs: vec![plain_run(&[1, 2, 3, 1], "Outer item")],
                },
            },
            Block {
                anchor: anchor(&[1, 2, 3, 1, 1, 1]),
                kind: BlockKind::ListItem {
                    ordered: false,
                    number: None,
                    depth: 1,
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
        assert_eq!(link_span.link.as_ref(), Some(&link_target));
        let note_span = p_line.spans.iter().find(|s| s.text == "[1]").unwrap();
        assert!(note_span.style.is_note_ref);
        assert_eq!(note_span.link.as_ref(), Some(&note_target));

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
                for offset in 0..mapping.cell_width {
                    let col = mapping.start_cell + offset;
                    let resolved = layout80
                        .position_at(line_idx, col)
                        .expect("cell must resolve to logical position");
                    assert_eq!(resolved, &mapping.logical);
                    let (fwd_line, fwd_col) = layout80
                        .cell_for_position(resolved)
                        .expect("logical position must map back to cell");
                    assert_eq!(fwd_line, line_idx);
                    assert_eq!(fwd_col, mapping.start_cell);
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
                .any(|m| m.logical.byte_offset == first_vis.byte_offset),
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
}
