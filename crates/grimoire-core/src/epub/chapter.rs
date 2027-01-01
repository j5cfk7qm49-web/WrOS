//! Versioned logical text model for an EPUB chapter's XHTML.
//!
//! No layout, no screen coordinates, no filesystem access. Pull-parses XHTML
//! through [`BoundedXml`] so depth (64), attribute (64), event (100,000),
//! normalized data (4 MiB), links+IDs (8,192), and table cell (1,024) limits
//! apply before building structures.

use std::collections::{HashMap, HashSet};

use quick_xml::events::Event;
use unicode_normalization::UnicodeNormalization;

use super::archive::resolve_relative_href;
use super::limits::{
    EpubError, LimitKind, MAX_LINKS_AND_IDS, MAX_NORMALIZED_ITEM_BYTES, MAX_TABLE_CELLS,
};
use super::xml::{
    BoundedXml, attr_local_chapter, local_name, resolve_chapter_general_ref, unescape_chapter_text,
};

/// Schema version stamped on every [`ChapterStream`] so anchors survive upgrades.
pub const CHAPTER_STREAM_VERSION: u32 = 1;

/// Maximum preserved leading-whitespace indent cells for verse/preformatted lines.
const MAX_VERSE_INDENT: usize = 16;

/// Stable structural anchor mapped back to the source XHTML element tree.
///
/// `element_path` records 1-based child element indices from the XHTML document
/// root (matching EPUB CFI structural steps), making positions deterministic
/// across repeated parses and terminal resizes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NodeAnchor {
    pub element_path: Vec<u32>,
    pub id: Option<String>,
    /// Odd source step for text between the enclosing element's children.
    pub text_step: Option<u32>,
}

/// Fixed-layout classification for a spine item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixedLayoutKind {
    /// Normal reflowable chapter.
    Reflowable,
    /// Fixed-layout page supplied by a single local image (including a simple SVG
    /// wrapper containing one local bitmap and no other text).
    SinglePicturePage {
        figure_id: String,
        image_path: String,
        caption: Option<String>,
        alt: Option<String>,
    },
    /// Fixed-layout page with text or multiple elements (reader displays text in
    /// source order with the design's one-line notice).
    FixedText,
}

/// Versioned logical text stream for a single XHTML spine item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterStream {
    pub version: u32,
    pub path: String,
    pub layout: FixedLayoutKind,
    pub blocks: Vec<Block>,
    pub notes: Vec<NoteTarget>,
    pub ids: HashMap<String, NodeAnchor>,
    pub directions: HashMap<Vec<u32>, Direction>,
    pub(crate) package_steps: Option<(u32, u32)>,
    pub(crate) text_steps: HashMap<Vec<u32>, Option<(u32, usize)>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Auto,
    LeftToRight,
    RightToLeft,
}

/// A logical content block with its source XHTML anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub anchor: NodeAnchor,
    pub kind: BlockKind,
}

/// Semantic block kinds preserved from EPUB XHTML.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Heading {
        level: u8,
        runs: Vec<Run>,
    },
    Paragraph {
        runs: Vec<Run>,
    },
    ListItem {
        item: u64,
        ordered: bool,
        number: Option<u64>,
        depth: usize,
        /// A later paragraph of the same item: no marker, but lined up with the item's text.
        continued: bool,
        runs: Vec<Run>,
    },
    BlockQuote {
        depth: usize,
        runs: Vec<Run>,
    },
    Preformatted {
        lines: Vec<VerseLine>,
    },
    Table(TableBlock),
    Figure(FigureBlock),
}

/// One line inside verse or preformatted text, preserving leading/nested indent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerseLine {
    pub indent: usize,
    pub runs: Vec<Run>,
}

/// A parsed table presented as a caption plus rows of labelled fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableBlock {
    pub caption: Option<String>,
    pub rows: Vec<TableRow>,
    pub complex: bool,
}

/// A single data row inside a [`TableBlock`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableRow {
    pub fields: Vec<TableField>,
}

/// A labelled cell inside a [`TableRow`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableField {
    pub header: Option<String>,
    pub value: String,
}

/// A figure or standalone image with checked local path, caption, and alt text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FigureBlock {
    pub figure_id: String,
    /// Normalized path inside the EPUB archive, or `None` if remote/missing.
    pub image_path: Option<String>,
    pub caption: Vec<Run>,
    pub alt: Option<String>,
}

/// A local footnote/endnote definition marked by EPUB semantics or DPUB-ARIA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteTarget {
    pub id: String,
    pub anchor: NodeAnchor,
    pub blocks: Vec<Block>,
}

/// Semantic inline styling for a [`Run`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RunStyle {
    pub strong: bool,
    pub emphasis: bool,
}

/// An internal link target resolved inside the same EPUB archive.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LinkTarget {
    pub path: String,
    pub fragment: Option<String>,
}

/// A contiguous styled inline run with its source XHTML anchor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub anchor: NodeAnchor,
    pub text: String,
    pub style: RunStyle,
    pub link: Option<LinkTarget>,
    pub is_note_ref: bool,
}

struct Budget {
    normalized_bytes: usize,
    links_and_ids: usize,
}

impl Budget {
    fn new() -> Self {
        Self {
            normalized_bytes: 0,
            links_and_ids: 0,
        }
    }

    fn charge_text(&mut self, bytes: usize) -> Result<(), EpubError> {
        self.normalized_bytes = self
            .normalized_bytes
            .checked_add(bytes)
            .ok_or(EpubError::LimitExceeded(LimitKind::NormalizedItemBytes))?;
        if self.normalized_bytes > MAX_NORMALIZED_ITEM_BYTES {
            return Err(EpubError::LimitExceeded(LimitKind::NormalizedItemBytes));
        }
        Ok(())
    }

    fn charge_link_or_id(&mut self) -> Result<(), EpubError> {
        self.links_and_ids += 1;
        if self.links_and_ids > MAX_LINKS_AND_IDS {
            return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct ListState {
    ordered: bool,
    next_number: u64,
    item: Option<u64>,
    /// The number of the item that is open.
    number: Option<u64>,
    /// How many quotes the list is in. A deeper quote is inside the item.
    quotes: usize,
}

/// What text outside any other block belongs to.
fn loose_text(lists: &[ListState], quotes: usize) -> InlineTarget {
    if let Some(list) = lists.last()
        && list.quotes == quotes
        && let Some(item) = list.item
    {
        InlineTarget::ListItem {
            item,
            ordered: list.ordered,
            number: list.number,
            depth: lists.len() - 1,
            continued: true,
        }
    } else if quotes > 0 {
        InlineTarget::BlockQuote { depth: quotes }
    } else {
        InlineTarget::Paragraph
    }
}

struct PendingTable {
    anchor: NodeAnchor,
    caption: Option<String>,
    in_caption: bool,
    caption_buf: String,
    rows: Vec<Vec<RawCell>>,
    current_row: Option<Vec<RawCell>>,
    current_cell: Option<RawCell>,
    cell_count: usize,
    nested_depth: Option<usize>,
    complex: bool,
}

impl PendingTable {
    fn text_buffer(&mut self) -> Option<&mut String> {
        if self.in_caption {
            Some(&mut self.caption_buf)
        } else {
            self.current_cell.as_mut().map(|cell| &mut cell.text)
        }
    }

    fn count_cell(&mut self) -> Result<(), EpubError> {
        self.cell_count += 1;
        if self.cell_count > MAX_TABLE_CELLS {
            return Err(EpubError::LimitExceeded(LimitKind::TableCells));
        }
        Ok(())
    }
}

struct RawCell {
    id: Option<String>,
    is_header: bool,
    headers_attr: Vec<String>,
    colspan: usize,
    rowspan: usize,
    text: String,
}

struct PendingFigure {
    anchor: NodeAnchor,
    figure_id: String,
    image_path: Option<String>,
    alt: Option<String>,
    in_caption: bool,
    pictures: usize,
    caption_runs: Vec<Run>,
    slot: Option<usize>,
    in_note: bool,
}

struct PendingNote {
    outer_lists: Vec<ListState>,
    id: String,
    anchor: NodeAnchor,
    xml_depth: usize,
    blocks: Vec<Block>,
}

enum InlineTarget {
    Heading(u8),
    Paragraph,
    ListItem {
        item: u64,
        ordered: bool,
        number: Option<u64>,
        depth: usize,
        continued: bool,
    },
    BlockQuote {
        depth: usize,
    },
}

struct ActiveBlock {
    anchor: NodeAnchor,
    target: InlineTarget,
    runs: Vec<Run>,
}

struct ActivePre {
    anchor: NodeAnchor,
    start_depth: usize,
    lines: Vec<VerseLine>,
    current_indent: Option<usize>,
    current_runs: Vec<Run>,
    extra_indent: usize,
}

/// Parse an XHTML chapter into a versioned logical [`ChapterStream`].
///
/// Only links and image references resolving to paths present in `archive_entries`
/// are kept as navigable/local targets; external URLs and scripts are ignored.
pub fn parse_xhtml_chapter(
    chapter_path: &str,
    xhtml: &str,
    fixed_layout: bool,
    archive_entries: &HashSet<String>,
) -> Result<ChapterStream, EpubError> {
    parse_in_archive(
        chapter_path,
        xhtml,
        fixed_layout,
        &|path| archive_entries.contains(path),
        &|| Ok(()),
    )
}

#[cfg(test)]
pub(super) fn normalized_bytes(
    chapter_path: &str,
    xhtml: &str,
    fixed_layout: bool,
    archive_entries: &HashSet<String>,
) -> Result<usize, EpubError> {
    parse_in_archive_measured(
        chapter_path,
        xhtml,
        fixed_layout,
        &|path| archive_entries.contains(path),
        &|| Ok(()),
    )
    .map(|(_, bytes)| bytes)
}

pub(super) fn parse_in_archive(
    chapter_path: &str,
    xhtml: &str,
    fixed_layout: bool,
    archive_contains: &dyn Fn(&str) -> bool,
    check: &dyn Fn() -> Result<(), EpubError>,
) -> Result<ChapterStream, EpubError> {
    parse_in_archive_measured(chapter_path, xhtml, fixed_layout, archive_contains, check)
        .map(|(stream, _)| stream)
}

fn parse_in_archive_measured(
    chapter_path: &str,
    xhtml: &str,
    fixed_layout: bool,
    archive_contains: &dyn Fn(&str) -> bool,
    check: &dyn Fn() -> Result<(), EpubError>,
) -> Result<(ChapterStream, usize), EpubError> {
    let mut parser = BoundedXml::new_chapter(xhtml);
    let mut budget = Budget::new();

    // Structural path tracker: child_counts[d] = number of child elements seen at depth d.
    let mut child_counts: Vec<u32> = vec![0];
    let mut elem_path: Vec<u32> = Vec::new();
    let mut xml_depth = 0usize;

    let mut ignore_depth: Option<usize> = None;
    let mut in_body = false;
    let mut seen_body = false;

    let mut strong_depth = 0usize;
    let mut emphasis_depth = 0usize;
    let mut active_link: Option<(usize, Option<LinkTarget>, bool)> = None;

    let mut list_stack: Vec<ListState> = Vec::new();
    let mut item = 0;
    let mut blockquote_depth = 0usize;
    let mut verse_containers = Vec::new();

    let mut active_block: Option<ActiveBlock> = None;
    let mut active_pre: Option<ActivePre> = None;
    let mut active_table: Option<PendingTable> = None;
    let mut figure_stack: Vec<PendingFigure> = Vec::new();
    let mut active_note: Option<PendingNote> = None;

    let mut figure_counter = 0usize;
    let mut blocks: Vec<Block> = Vec::new();
    let mut notes: Vec<NoteTarget> = Vec::new();
    let mut ids: HashMap<String, NodeAnchor> = HashMap::new();
    let mut ambiguous_ids = HashSet::new();
    let mut directions = HashMap::new();
    let mut text_steps = HashMap::new();

    let push_block =
        |block: Block, active_note: &mut Option<PendingNote>, blocks: &mut Vec<Block>| {
            if let Some(note) = active_note.as_mut() {
                note.blocks.push(block);
            } else {
                blocks.push(block);
            }
        };

    let flush_active_block = |active_block: &mut Option<ActiveBlock>,
                              active_note: &mut Option<PendingNote>,
                              blocks: &mut Vec<Block>| {
        if let Some(mut blk) = active_block.take() {
            trim_edge_spaces(&mut blk.runs);
            if !blk.runs.is_empty() {
                let kind = match blk.target {
                    InlineTarget::Heading(level) => BlockKind::Heading {
                        level,
                        runs: blk.runs,
                    },
                    InlineTarget::Paragraph => BlockKind::Paragraph { runs: blk.runs },
                    InlineTarget::ListItem {
                        item,
                        ordered,
                        number,
                        depth,
                        continued,
                    } => BlockKind::ListItem {
                        item,
                        ordered,
                        number,
                        depth,
                        continued,
                        runs: blk.runs,
                    },
                    InlineTarget::BlockQuote { depth } => BlockKind::BlockQuote {
                        depth,
                        runs: blk.runs,
                    },
                };
                push_block(
                    Block {
                        anchor: blk.anchor,
                        kind,
                    },
                    active_note,
                    blocks,
                );
            }
        }
    };

    let flush_active_pre = |active_pre: &mut Option<ActivePre>,
                            active_note: &mut Option<PendingNote>,
                            blocks: &mut Vec<Block>| {
        if let Some(mut pre) = active_pre.take() {
            if !pre.current_runs.is_empty() || pre.current_indent.is_some() {
                pre.finish_line();
            }
            if !pre.lines.is_empty() {
                push_block(
                    Block {
                        anchor: pre.anchor,
                        kind: BlockKind::Preformatted { lines: pre.lines },
                    },
                    active_note,
                    blocks,
                );
            }
        }
    };

    loop {
        check()?;
        match parser.next_event()? {
            Event::Start(e) => {
                let step = child_counts.last_mut().map_or(1, |c| {
                    *c += 1;
                    *c
                });
                elem_path.push(step);
                child_counts.push(0);
                xml_depth += 1;

                let qname = e.name();
                let name = local_name(qname.as_ref());

                if xml_depth == 1 {
                    check_chapter_root(name)?;
                }
                if ignore_depth.is_some() {
                    continue;
                }
                if is_ignored_element(name) {
                    ignore_depth = Some(xml_depth);
                    continue;
                }

                let direction = match attr_local_chapter(&e, b"dir")?.as_deref() {
                    Some("ltr") => Some(Direction::LeftToRight),
                    Some("rtl") => Some(Direction::RightToLeft),
                    Some("auto") => Some(Direction::Auto),
                    _ => None,
                };
                if let Some(direction) = direction {
                    budget.charge_text(64 + elem_path.len() * size_of::<u32>())?;
                    directions.insert(elem_path.clone(), direction);
                }
                if name == b"body" {
                    in_body = true;
                    seen_body = true;
                    continue;
                }
                if !in_body && seen_body {
                    continue;
                }

                let elem_id = attr_local_chapter(&e, b"id")?.filter(|s| !s.trim().is_empty());
                let anchor = NodeAnchor {
                    element_path: elem_path.clone(),
                    id: elem_id.clone(),
                    text_step: None,
                };
                if let Some(ref id_val) = elem_id {
                    budget.charge_link_or_id()?;
                    budget
                        .charge_text(2 * id_val.len() + 96 + elem_path.len() * size_of::<u32>())?;
                    record_id(&mut ids, &mut ambiguous_ids, id_val, &anchor);
                }

                if let Some(table) = active_table.as_mut() {
                    if name == b"table" && table.nested_depth.is_none() {
                        table.complex = true;
                        table.nested_depth = Some(xml_depth);
                        push_table_space(table, &mut budget)?;
                    } else if table.nested_depth.is_some() && matches!(name, b"td" | b"th") {
                        table.count_cell()?;
                    }
                    if table.nested_depth.is_some() {
                        continue;
                    }
                }

                // Detect EPUB semantics or DPUB-ARIA note containers (including WrOS exported notes).
                let epub_type = attr_local_chapter(&e, b"type")?.unwrap_or_default();
                let role = attr_local_chapter(&e, b"role")?.unwrap_or_default();
                if active_note.is_none() && is_note_container(&epub_type, &role) {
                    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                    let note_id = elem_id
                        .clone()
                        .unwrap_or_else(|| format!("note-{}", notes.len() + 1));
                    active_note = Some(PendingNote {
                        outer_lists: std::mem::take(&mut list_stack),
                        id: note_id,
                        anchor: anchor.clone(),
                        xml_depth,
                        blocks: Vec::new(),
                    });
                    continue;
                }

                // Table elements.
                if name == b"table" {
                    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                    active_table = Some(PendingTable {
                        anchor,
                        caption: None,
                        in_caption: false,
                        caption_buf: String::new(),
                        rows: Vec::new(),
                        current_row: None,
                        current_cell: None,
                        cell_count: 0,
                        nested_depth: None,
                        complex: false,
                    });
                    continue;
                }
                if let Some(table) = active_table.as_mut() {
                    match name {
                        b"p" | b"div" => push_table_space(table, &mut budget)?,
                        b"caption" => {
                            table.in_caption = true;
                            table.caption_buf.clear();
                        }
                        b"tr" => {
                            table.current_row = Some(Vec::new());
                        }
                        b"th" | b"td" => {
                            table.count_cell()?;
                            let colspan = attr_local_chapter(&e, b"colspan")?
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .filter(|&n| n >= 1)
                                .unwrap_or(1)
                                .min(64);
                            let rowspan = attr_local_chapter(&e, b"rowspan")?
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .filter(|&n| n >= 1)
                                .unwrap_or(1)
                                .min(64);
                            let headers_attr = attr_local_chapter(&e, b"headers")?
                                .filter(|value| value.len() <= 4096)
                                .map(|h| h.split_whitespace().take(64).map(str::to_owned).collect())
                                .unwrap_or_default();
                            table.current_cell = Some(RawCell {
                                id: elem_id,
                                is_header: name == b"th",
                                headers_attr,
                                colspan,
                                rowspan,
                                text: String::new(),
                            });
                        }
                        _ => {}
                    }
                    continue;
                }

                // Figures and captions.
                if name == b"figure" {
                    budget.charge_text(size_of::<Block>() + elem_path.len() * size_of::<u32>())?;
                    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                    figure_counter += 1;
                    let figure_id = elem_id.unwrap_or_else(|| format!("fig-{figure_counter}"));
                    let in_note = active_note.is_some();
                    figure_stack.push(PendingFigure {
                        anchor,
                        figure_id,
                        image_path: None,
                        alt: None,
                        in_caption: false,
                        pictures: 0,
                        caption_runs: Vec::new(),
                        slot: None,
                        in_note,
                    });
                    continue;
                }
                if name == b"figcaption"
                    && let Some(fig) = figure_stack.last_mut()
                {
                    fig.in_caption = true;
                    continue;
                }

                // Inline/embedded images inside `<figure>` or standalone (`<img>` or SVG `<image>`).
                if name == b"img" || name == b"svg" {
                    let image = if name == b"svg" {
                        let picture = read_svg_wrapper(&mut parser, &e, check)?;
                        elem_path.pop();
                        child_counts.pop();
                        xml_depth -= 1;
                        picture
                    } else {
                        image_attributes(&e)?
                    };
                    handle_image_element(
                        image,
                        chapter_path,
                        archive_contains,
                        anchor,
                        &mut figure_counter,
                        &mut figure_stack,
                        &mut active_block,
                        &mut active_pre,
                        &mut active_note,
                        &mut blocks,
                        &mut budget,
                    )?;
                    continue;
                }

                // Verse / preformatted blocks.
                if name == b"pre" || is_verse_container(&epub_type, &role) {
                    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                    if active_pre.is_none() {
                        active_pre = Some(ActivePre {
                            anchor,
                            start_depth: xml_depth,
                            lines: Vec::new(),
                            current_indent: None,
                            current_runs: Vec::new(),
                            extra_indent: verse_containers
                                .len()
                                .saturating_mul(2)
                                .min(MAX_VERSE_INDENT),
                        });
                    }
                    if is_verse_container(&epub_type, &role) {
                        verse_containers.push(xml_depth);
                    }
                    continue;
                }

                // Block containers.
                match name {
                    b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                        let level = name[1] - b'0';
                        active_block = Some(ActiveBlock {
                            anchor,
                            target: InlineTarget::Heading(level),
                            runs: Vec::new(),
                        });
                    }
                    b"p" => {
                        if let Some(pre) = active_pre.as_mut() {
                            if !pre.current_runs.is_empty() || pre.current_indent.is_some() {
                                pre.lines.push(VerseLine {
                                    indent: pre
                                        .current_indent
                                        .take()
                                        .unwrap_or(0)
                                        .saturating_add(pre.extra_indent)
                                        .min(MAX_VERSE_INDENT),
                                    runs: std::mem::take(&mut pre.current_runs),
                                });
                            }
                        } else if figure_stack.last().is_none_or(|f| !f.in_caption) {
                            let keep_empty_list_item = matches!(
                                active_block.as_ref(),
                                Some(ActiveBlock {
                                    target: InlineTarget::ListItem { .. },
                                    runs,
                                    ..
                                }) if runs.iter().all(|r| r.text.trim().is_empty())
                            );
                            if keep_empty_list_item {
                                if let Some(blk) = active_block.as_mut() {
                                    blk.runs.clear();
                                }
                            } else {
                                flush_active_block(
                                    &mut active_block,
                                    &mut active_note,
                                    &mut blocks,
                                );
                                active_block = Some(ActiveBlock {
                                    anchor,
                                    target: loose_text(&list_stack, blockquote_depth),
                                    runs: Vec::new(),
                                });
                            }
                        }
                    }
                    b"blockquote" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                        blockquote_depth += 1;
                    }
                    b"ol" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        let start = attr_local_chapter(&e, b"start")?
                            .and_then(|v| v.trim().parse::<u64>().ok())
                            .unwrap_or(1);
                        list_stack.push(ListState {
                            ordered: true,
                            next_number: start,
                            item: None,
                            number: None,
                            quotes: blockquote_depth,
                        });
                    }
                    b"ul" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        list_stack.push(ListState {
                            ordered: false,
                            next_number: 1,
                            item: None,
                            number: None,
                            quotes: blockquote_depth,
                        });
                    }
                    b"li" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        let depth = list_stack.len().saturating_sub(1);
                        item += 1;
                        let (ordered, number) = if let Some(top) = list_stack.last_mut() {
                            top.item = Some(item);
                            if top.ordered {
                                let explicit = attr_local_chapter(&e, b"value")?
                                    .and_then(|v| v.trim().parse::<u64>().ok());
                                let num = explicit.unwrap_or(top.next_number);
                                top.next_number = num.saturating_add(1);
                                top.number = Some(num);
                                (true, Some(num))
                            } else {
                                (false, None)
                            }
                        } else {
                            (false, None)
                        };
                        active_block = Some(ActiveBlock {
                            anchor,
                            target: InlineTarget::ListItem {
                                item,
                                ordered,
                                number,
                                depth,
                                continued: false,
                            },
                            runs: Vec::new(),
                        });
                    }
                    b"strong" | b"b" => strong_depth += 1,
                    b"em" | b"i" | b"cite" => emphasis_depth += 1,
                    b"a" => {
                        let href = attr_local_chapter(&e, b"href")?;
                        let is_note_ref = is_noteref_anchor(&epub_type, &role);
                        let resolved =
                            resolve_internal_link(chapter_path, href.as_deref(), archive_contains);
                        if resolved.is_some() {
                            budget.charge_link_or_id()?;
                        }
                        active_link = Some((xml_depth, resolved, is_note_ref));
                    }
                    _ => {}
                }
            }
            Event::Empty(e) => {
                let step = child_counts.last_mut().map_or(1, |c| {
                    *c += 1;
                    *c
                });
                let mut empty_path = elem_path.clone();
                empty_path.push(step);

                if ignore_depth.is_some() || (!in_body && seen_body) {
                    continue;
                }

                let qname = e.name();
                let name = local_name(qname.as_ref());
                if xml_depth == 0 {
                    check_chapter_root(name)?;
                }
                if is_ignored_element(name) {
                    continue;
                }
                let elem_id = attr_local_chapter(&e, b"id")?.filter(|s| !s.trim().is_empty());
                let anchor = NodeAnchor {
                    element_path: empty_path,
                    id: elem_id.clone(),
                    text_step: None,
                };
                if let Some(ref id_val) = elem_id {
                    budget.charge_link_or_id()?;
                    budget.charge_text(
                        2 * id_val.len() + 96 + anchor.element_path.len() * size_of::<u32>(),
                    )?;
                    record_id(&mut ids, &mut ambiguous_ids, id_val, &anchor);
                }
                if let Some(table) = active_table.as_mut() {
                    if matches!(name, b"th" | b"td") {
                        table.count_cell()?;
                        if table.nested_depth.is_none()
                            && let Some(row) = table.current_row.as_mut()
                        {
                            row.push(RawCell {
                                id: None,
                                is_header: name == b"th",
                                headers_attr: Vec::new(),
                                colspan: 1,
                                rowspan: 1,
                                text: String::new(),
                            });
                        }
                    } else if name == b"br" {
                        push_table_space(table, &mut budget)?;
                    }
                    continue;
                }
                if name == b"img" || name == b"svg" {
                    let image = if name == b"svg" {
                        (None, attr_local_chapter(&e, b"aria-label")?)
                    } else {
                        image_attributes(&e)?
                    };
                    handle_image_element(
                        image,
                        chapter_path,
                        archive_contains,
                        anchor,
                        &mut figure_counter,
                        &mut figure_stack,
                        &mut active_block,
                        &mut active_pre,
                        &mut active_note,
                        &mut blocks,
                        &mut budget,
                    )?;
                } else if name == b"br" {
                    if let Some(pre) = active_pre.as_mut() {
                        budget.charge_text(size_of::<VerseLine>())?;
                        pre.lines.push(VerseLine {
                            indent: pre
                                .current_indent
                                .take()
                                .unwrap_or(0)
                                .saturating_add(pre.extra_indent)
                                .min(MAX_VERSE_INDENT),
                            runs: std::mem::take(&mut pre.current_runs),
                        });
                    } else if let Some(blk) = active_block.as_mut() {
                        // Convert paragraph with `<br/>` into a verse/preformatted block?
                        // Keep explicit `\n` inside the run so verse line breaks survive.
                        budget.charge_text(
                            1 + size_of::<Run>() + anchor.element_path.len() * size_of::<u32>(),
                        )?;
                        blk.runs.push(Run {
                            anchor,
                            text: "\n".into(),
                            style: RunStyle::default(),
                            link: None,
                            is_note_ref: false,
                        });
                    }
                }
            }
            ev @ (Event::Text(_) | Event::GeneralRef(_) | Event::CData(_)) => {
                if ignore_depth.is_some() || (!in_body && seen_body) {
                    continue;
                }
                let plain_text = matches!(ev, Event::Text(_) | Event::CData(_));
                let unescaped = match ev {
                    Event::Text(t) => {
                        let raw = std::str::from_utf8(t.as_ref())
                            .map_err(|_| EpubError::Damaged("non-UTF-8 XHTML text".into()))?;
                        unescape_chapter_text(raw)?.into_owned()
                    }
                    Event::GeneralRef(r) => resolve_chapter_general_ref(&r)?,
                    Event::CData(data) => std::str::from_utf8(data.as_ref())
                        .map_err(|_| EpubError::Damaged("non-UTF-8 XHTML CDATA".into()))?
                        .to_owned(),
                    _ => unreachable!(),
                };

                if let Some(table) = active_table.as_mut() {
                    if let Some(buf) = table.text_buffer() {
                        append_inline_fragment(buf, &unescaped, &mut budget)?;
                    }
                    continue;
                }

                let style = RunStyle {
                    strong: strong_depth > 0,
                    emphasis: emphasis_depth > 0,
                };
                let (link, is_note_ref) = match &active_link {
                    Some((_, target, nr)) => (target.clone(), *nr),
                    None => (None, false),
                };
                let anchor = NodeAnchor {
                    element_path: elem_path.clone(),
                    id: None,
                    text_step: Some(2 * child_counts.last().copied().unwrap_or(0) + 1),
                };

                if let Some(pre) = active_pre.as_mut() {
                    push_pre_text(
                        pre,
                        &unescaped,
                        anchor,
                        style,
                        link,
                        is_note_ref,
                        &mut budget,
                    )?;
                    continue;
                }

                let text = normalize_inline_text(&unescaped, true);
                let spot =
                    (plain_text && text == unescaped && !text.is_empty() && text.trim() == text)
                        .then(|| {
                            (
                                2 * child_counts.last().copied().unwrap_or(0) + 1,
                                text.len(),
                            )
                        });
                if let Some(existing) = text_steps.get_mut(&elem_path) {
                    *existing = None;
                } else {
                    budget.charge_text(64 + elem_path.len() * size_of::<u32>())?;
                    text_steps.insert(elem_path.clone(), spot);
                }
                if text.is_empty() {
                    continue;
                }

                if let Some(fig) = figure_stack.last_mut()
                    && fig.in_caption
                {
                    push_run(
                        &mut fig.caption_runs,
                        anchor,
                        text,
                        style,
                        link,
                        is_note_ref,
                        &mut budget,
                    )?;
                    continue;
                }

                if active_block.is_none() {
                    if text.trim().is_empty() {
                        continue;
                    }
                    active_block = Some(ActiveBlock {
                        anchor: anchor.clone(),
                        target: loose_text(&list_stack, blockquote_depth),
                        runs: Vec::new(),
                    });
                }
                if let Some(blk) = active_block.as_mut() {
                    push_run(
                        &mut blk.runs,
                        anchor,
                        text,
                        style,
                        link,
                        is_note_ref,
                        &mut budget,
                    )?;
                }
            }
            Event::End(e) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());

                if let Some(depth) = ignore_depth {
                    if xml_depth == depth {
                        ignore_depth = None;
                    }
                    elem_path.pop();
                    child_counts.pop();
                    xml_depth = xml_depth.saturating_sub(1);
                    continue;
                }

                if verse_containers.last() == Some(&xml_depth) {
                    verse_containers.pop();
                }
                if active_pre
                    .as_ref()
                    .is_some_and(|pre| pre.start_depth == xml_depth)
                {
                    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                }

                if let Some(table) = active_table.as_mut()
                    && let Some(depth) = table.nested_depth
                {
                    if xml_depth == depth {
                        table.nested_depth = None;
                    }
                    if matches!(name, b"table" | b"tr" | b"th" | b"td" | b"p" | b"div") {
                        push_table_space(table, &mut budget)?;
                    }
                    elem_path.pop();
                    child_counts.pop();
                    xml_depth -= 1;
                    continue;
                }

                if let Some(ref note) = active_note
                    && xml_depth == note.xml_depth
                {
                    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                    if let Some(done) = active_note.take() {
                        list_stack = done.outer_lists;
                        notes.push(NoteTarget {
                            id: done.id,
                            anchor: done.anchor,
                            blocks: done.blocks,
                        });
                    }
                    elem_path.pop();
                    child_counts.pop();
                    xml_depth = xml_depth.saturating_sub(1);
                    continue;
                }

                if let Some(table) = active_table.as_mut() {
                    match name {
                        b"caption" => {
                            table.in_caption = false;
                            let cap = table.caption_buf.trim().to_owned();
                            if !cap.is_empty() {
                                table.caption = Some(cap);
                            }
                        }
                        b"th" | b"td" => {
                            if let Some(mut cell) = table.current_cell.take()
                                && let Some(row) = table.current_row.as_mut()
                            {
                                cell.text.truncate(cell.text.trim_end().len());
                                row.push(cell);
                            }
                        }
                        b"tr" => {
                            if let Some(row) = table.current_row.take()
                                && !row.is_empty()
                            {
                                table.rows.push(row);
                            }
                        }
                        b"table" => {
                            if let Some(done) = active_table.take() {
                                let built = finalize_table(done, &mut budget)?;
                                push_block(built, &mut active_note, &mut blocks);
                            }
                        }
                        _ => {}
                    }
                    elem_path.pop();
                    child_counts.pop();
                    xml_depth = xml_depth.saturating_sub(1);
                    continue;
                }

                match name {
                    b"body" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                        in_body = false;
                    }
                    b"figure" => {
                        if let Some(mut fig) = figure_stack.pop() {
                            trim_edge_spaces(&mut fig.caption_runs);
                            let completed = Block {
                                anchor: fig.anchor,
                                kind: BlockKind::Figure(FigureBlock {
                                    figure_id: fig.figure_id,
                                    image_path: fig.image_path.filter(|_| fig.pictures == 1),
                                    caption: fig.caption_runs,
                                    alt: fig.alt,
                                }),
                            };
                            let target = if fig.in_note {
                                active_note.as_mut().map(|note| &mut note.blocks)
                            } else {
                                Some(&mut blocks)
                            };
                            if let Some(slot_idx) = fig.slot
                                && let Some(target) = target
                                && let Some(slot) = target.get_mut(slot_idx)
                            {
                                *slot = completed;
                            } else {
                                flush_active_block(
                                    &mut active_block,
                                    &mut active_note,
                                    &mut blocks,
                                );
                                flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                                push_block(completed, &mut active_note, &mut blocks);
                            }
                        }
                    }
                    b"figcaption" => {
                        if let Some(fig) = figure_stack.last_mut() {
                            fig.in_caption = false;
                        }
                    }
                    b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" | b"p" | b"li" => {
                        if name == b"li"
                            && let Some(top) = list_stack.last_mut()
                        {
                            top.item = None;
                        }
                        if active_pre.is_none() {
                            flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        } else if name == b"p"
                            && let Some(pre) = active_pre.as_mut()
                            && (!pre.current_runs.is_empty() || pre.current_indent.is_some())
                        {
                            budget.charge_text(size_of::<VerseLine>())?;
                            pre.lines.push(VerseLine {
                                indent: pre
                                    .current_indent
                                    .take()
                                    .unwrap_or(0)
                                    .saturating_add(pre.extra_indent)
                                    .min(MAX_VERSE_INDENT),
                                runs: std::mem::take(&mut pre.current_runs),
                            });
                        }
                    }
                    b"blockquote" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        blockquote_depth = blockquote_depth.saturating_sub(1);
                    }
                    b"ol" | b"ul" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        list_stack.pop();
                    }
                    b"strong" | b"b" => strong_depth = strong_depth.saturating_sub(1),
                    b"em" | b"i" | b"cite" => emphasis_depth = emphasis_depth.saturating_sub(1),
                    b"a" if active_link
                        .as_ref()
                        .is_some_and(|(d, _, _)| *d == xml_depth) =>
                    {
                        active_link = None;
                    }
                    _ => {}
                }

                elem_path.pop();
                child_counts.pop();
                xml_depth = xml_depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }

    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);

    let layout = classify_fixed_layout(fixed_layout, &blocks);

    Ok((
        ChapterStream {
            version: CHAPTER_STREAM_VERSION,
            path: chapter_path.to_owned(),
            layout,
            blocks,
            notes,
            ids,
            directions,
            package_steps: None,
            text_steps,
        },
        budget.normalized_bytes,
    ))
}

fn record_id(
    ids: &mut HashMap<String, NodeAnchor>,
    ambiguous: &mut HashSet<String>,
    id: &str,
    anchor: &NodeAnchor,
) {
    if ids.remove(id).is_some() {
        ambiguous.insert(id.into());
    } else if !ambiguous.contains(id) {
        ids.insert(id.into(), anchor.clone());
    }
}

fn flush_active_into(
    active_block: &mut Option<ActiveBlock>,
    active_pre: &mut Option<ActivePre>,
    active_note: &mut Option<PendingNote>,
    blocks: &mut Vec<Block>,
    budget: &mut Budget,
) -> Result<(), EpubError> {
    if let Some(blk) = active_block.take() {
        let mut runs = blk.runs;
        trim_edge_spaces(&mut runs);
        if !runs.is_empty() {
            let kind = match blk.target {
                InlineTarget::Heading(level) => BlockKind::Heading { level, runs },
                InlineTarget::Paragraph => BlockKind::Paragraph { runs },
                InlineTarget::ListItem {
                    item,
                    ordered,
                    number,
                    depth,
                    continued,
                } => BlockKind::ListItem {
                    item,
                    ordered,
                    number,
                    depth,
                    continued,
                    runs,
                },
                InlineTarget::BlockQuote { depth } => BlockKind::BlockQuote { depth, runs },
            };
            let b = Block {
                anchor: blk.anchor,
                kind,
            };
            if let Some(note) = active_note.as_mut() {
                note.blocks.push(b);
            } else {
                blocks.push(b);
            }
        }
    }
    if let Some(pre) = active_pre.as_mut()
        && (!pre.lines.is_empty() || !pre.current_runs.is_empty() || pre.current_indent.is_some())
    {
        if !pre.current_runs.is_empty() || pre.current_indent.is_some() {
            budget.charge_text(size_of::<VerseLine>())?;
            pre.finish_line();
        }
        budget.charge_text(
            size_of::<Block>()
                + pre.anchor.element_path.len() * size_of::<u32>()
                + pre.anchor.id.as_ref().map_or(0, String::len),
        )?;
        let b = Block {
            anchor: pre.anchor.clone(),
            kind: BlockKind::Preformatted {
                lines: std::mem::take(&mut pre.lines),
            },
        };
        if let Some(note) = active_note.as_mut() {
            note.blocks.push(b);
        } else {
            blocks.push(b);
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_image_element(
    (raw_src, alt): (Option<String>, Option<String>),
    chapter_path: &str,
    archive_contains: &dyn Fn(&str) -> bool,
    anchor: NodeAnchor,
    figure_counter: &mut usize,
    figure_stack: &mut [PendingFigure],
    active_block: &mut Option<ActiveBlock>,
    active_pre: &mut Option<ActivePre>,
    active_note: &mut Option<PendingNote>,
    blocks: &mut Vec<Block>,
    budget: &mut Budget,
) -> Result<(), EpubError> {
    let local_image = raw_src.as_deref().and_then(|src| {
        let (path, _) = resolve_relative_href(chapter_path, src).ok()?;
        archive_contains(&path).then_some(path)
    });
    let alt = alt
        .map(|a| normalize_inline_text(&a, false))
        .filter(|a| !a.is_empty());
    if let Some(ref a) = alt {
        budget.charge_text(a.len())?;
    }
    budget.charge_text(
        size_of::<Block>()
            + anchor.element_path.len() * size_of::<u32>()
            + local_image.as_ref().map_or(0, String::len),
    )?;

    if let Some(fig) = figure_stack
        .last_mut()
        .filter(|fig| fig.in_note == active_note.is_some())
    {
        if fig.slot.is_none() {
            flush_active_into(active_block, active_pre, active_note, blocks, budget)?;
            let target = if fig.in_note {
                active_note.as_mut().map_or(&mut *blocks, |n| &mut n.blocks)
            } else {
                blocks
            };
            let slot = target.len();
            target.push(Block {
                anchor: fig.anchor.clone(),
                kind: BlockKind::Figure(FigureBlock {
                    figure_id: fig.figure_id.clone(),
                    image_path: None,
                    caption: Vec::new(),
                    alt: None,
                }),
            });
            fig.slot = Some(slot);
        }
        fig.pictures += 1;
        if fig.image_path.is_none() {
            fig.image_path = local_image;
        }
        if fig.alt.is_none() {
            fig.alt = alt;
        }
        return Ok(());
    }

    // Standalone image outside `<figure>`.
    flush_active_into(active_block, active_pre, active_note, blocks, budget)?;

    *figure_counter += 1;
    let figure_id = anchor
        .id
        .clone()
        .unwrap_or_else(|| format!("fig-{figure_counter}"));
    let fig_block = Block {
        anchor,
        kind: BlockKind::Figure(FigureBlock {
            figure_id,
            image_path: local_image,
            caption: Vec::new(),
            alt,
        }),
    };
    if let Some(note) = active_note.as_mut() {
        note.blocks.push(fig_block);
    } else {
        blocks.push(fig_block);
    }
    Ok(())
}

fn image_attributes(
    e: &quick_xml::events::BytesStart<'_>,
) -> Result<(Option<String>, Option<String>), EpubError> {
    Ok((
        attr_local_chapter(e, b"src")?.or(attr_local_chapter(e, b"href")?),
        attr_local_chapter(e, b"alt")?,
    ))
}

/// Recognize a direct, single bitmap in an inline SVG wrapper. Other SVGs supply
/// only inert text. Continue using the chapter's XML event and nesting limits.
fn read_svg_wrapper(
    parser: &mut BoundedXml<'_>,
    root: &quick_xml::events::BytesStart<'_>,
    check: &dyn Fn() -> Result<(), EpubError>,
) -> Result<(Option<String>, Option<String>), EpubError> {
    let mut src = None;
    let mut alt = attr_local_chapter(root, b"aria-label")?;
    let mut simple = true;
    let mut pictures = 0;
    let mut depth = 0;
    let mut text_depth = None;
    let mut text = String::new();
    loop {
        check()?;
        match parser.next_event()? {
            event @ (Event::Start(_) | Event::Empty(_)) => {
                let open = matches!(event, Event::Start(_));
                let e = match event {
                    Event::Start(e) | Event::Empty(e) => e,
                    _ => unreachable!(),
                };
                let name = e.name();
                match (depth, local_name(name.as_ref())) {
                    (0, b"image") => {
                        pictures += 1;
                        let (path, label) = image_attributes(&e)?;
                        src = path;
                        alt = alt.or(label);
                    }
                    (0, b"title" | b"desc") if open => text_depth = Some(1),
                    (0, b"text") if open => {
                        simple = false;
                        text_depth = Some(1);
                    }
                    _ => simple = false,
                }
                depth += usize::from(open);
            }
            Event::End(_) if depth == 0 => break,
            Event::End(_) => {
                if text_depth == Some(depth) {
                    text_depth = None;
                }
                depth -= 1;
            }
            Event::Text(t) if text_depth == Some(depth) => {
                let raw = std::str::from_utf8(t.as_ref())
                    .map_err(|_| EpubError::Damaged("non-UTF-8 SVG title".into()))?;
                text.push_str(&unescape_chapter_text(raw)?);
            }
            Event::GeneralRef(r) if text_depth == Some(depth) => {
                text.push_str(&resolve_chapter_general_ref(&r)?);
            }
            Event::CData(data) if text_depth == Some(depth) => {
                text.push_str(
                    std::str::from_utf8(data.as_ref())
                        .map_err(|_| EpubError::Damaged("non-UTF-8 SVG description".into()))?,
                );
            }
            Event::Text(t) if !t.iter().all(u8::is_ascii_whitespace) => simple = false,
            Event::CData(_) | Event::GeneralRef(_) => simple = false,
            Event::Eof => return Err(EpubError::Damaged("unclosed inline SVG".into())),
            _ => {}
        }
    }
    let text = normalize_inline_text(&text, false);
    Ok((
        src.filter(|_| simple && pictures == 1),
        alt.or_else(|| (!text.is_empty()).then_some(text)),
    ))
}

fn classify_fixed_layout(fixed_layout: bool, blocks: &[Block]) -> FixedLayoutKind {
    if !fixed_layout {
        return FixedLayoutKind::Reflowable;
    }
    if blocks.len() == 1
        && let BlockKind::Figure(fig) = &blocks[0].kind
        && let Some(image_path) = &fig.image_path
    {
        let caption_text: String = fig.caption.iter().map(|r| r.text.as_str()).collect();
        let caption = (!caption_text.trim().is_empty()).then_some(caption_text);
        return FixedLayoutKind::SinglePicturePage {
            figure_id: fig.figure_id.clone(),
            image_path: image_path.clone(),
            caption,
            alt: fig.alt.clone(),
        };
    }
    FixedLayoutKind::FixedText
}

fn finalize_table(table: PendingTable, budget: &mut Budget) -> Result<Block, EpubError> {
    let cells = table.rows.iter().flatten();
    let projected: usize = cells.clone().map(|cell| cell.colspan * cell.rowspan).sum();
    if table.complex || projected > MAX_TABLE_CELLS {
        return Ok(Block {
            anchor: table.anchor,
            kind: BlockKind::Table(TableBlock {
                caption: table.caption,
                rows: table
                    .rows
                    .into_iter()
                    .map(|row| TableRow {
                        fields: row
                            .into_iter()
                            .map(|cell| TableField {
                                header: None,
                                value: cell.text,
                            })
                            .collect(),
                    })
                    .collect(),
                complex: true,
            }),
        });
    }
    let header_by_id: HashMap<_, _> = cells
        .filter(|cell| cell.is_header)
        .filter_map(|cell| Some((cell.id.as_deref()?, cell.text.trim())))
        .collect();
    let mut col_headers: Vec<Option<&str>> = Vec::new();
    let mut active_rowspans: Vec<Option<(usize, &RawCell)>> = Vec::new();
    let mut complex = false;
    let mut out_rows: Vec<TableRow> = Vec::new();

    for (row_idx, raw_row) in table.rows.iter().enumerate() {
        let mut expanded = Vec::new();
        let mut col = 0usize;

        for cell in raw_row {
            if cell.colspan > 1 || cell.rowspan > 1 {
                complex = true;
            }
            for _ in 0..cell.colspan {
                drain_rowspans(row_idx, &mut col, &mut active_rowspans, &mut expanded);
                if active_rowspans.len() <= col {
                    active_rowspans.resize(col + 1, None);
                }
                if cell.rowspan > 1 {
                    active_rowspans[col] = Some((row_idx.saturating_add(cell.rowspan), cell));
                }
                expanded.push(cell);
                col += 1;
            }
        }
        drain_rowspans(row_idx, &mut col, &mut active_rowspans, &mut expanded);

        let all_headers = !expanded.is_empty() && expanded.iter().all(|cell| cell.is_header);
        if all_headers {
            if col_headers.len() < expanded.len() {
                col_headers.resize(expanded.len(), None);
            }
            for (idx, cell) in expanded.into_iter().enumerate() {
                let text = cell.text.trim();
                if !text.is_empty() {
                    col_headers[idx] = Some(text);
                }
            }
            continue;
        }

        let mut fields = Vec::with_capacity(expanded.len());
        for (idx, cell) in expanded.into_iter().enumerate() {
            let value = cell.text.trim();
            budget.charge_text(value.len() + size_of::<TableField>())?;
            let explicit: Vec<&str> = cell
                .headers_attr
                .iter()
                .filter_map(|id| header_by_id.get(id.as_str()).copied())
                .collect();
            let header = if explicit.is_empty() {
                if let Some(header) = col_headers.get(idx).copied().flatten() {
                    budget.charge_text(header.len())?;
                    Some(header.to_owned())
                } else {
                    None
                }
            } else {
                budget.charge_text(
                    explicit.iter().map(|text| text.len()).sum::<usize>()
                        + 3 * (explicit.len() - 1),
                )?;
                Some(explicit.join(" / "))
            };
            fields.push(TableField {
                header,
                value: value.to_owned(),
            });
        }
        if !fields.is_empty() {
            out_rows.push(TableRow { fields });
        }
    }

    if out_rows.is_empty() && !table.rows.is_empty() {
        for raw_row in &table.rows {
            let mut fields = Vec::with_capacity(raw_row.len());
            for cell in raw_row {
                let value = cell.text.trim();
                budget.charge_text(value.len() + size_of::<TableField>())?;
                fields.push(TableField {
                    header: None,
                    value: value.to_owned(),
                });
            }
            if !fields.is_empty() {
                out_rows.push(TableRow { fields });
            }
        }
    }

    Ok(Block {
        anchor: table.anchor,
        kind: BlockKind::Table(TableBlock {
            caption: table.caption,
            rows: out_rows,
            complex,
        }),
    })
}

fn drain_rowspans<'a>(
    row_idx: usize,
    col: &mut usize,
    active: &mut [Option<(usize, &'a RawCell)>],
    expanded: &mut Vec<&'a RawCell>,
) {
    while let Some(slot) = active.get_mut(*col) {
        let Some((end_row, cell)) = *slot else {
            break;
        };
        if row_idx >= end_row {
            *slot = None;
            break;
        }
        expanded.push(cell);
        *col += 1;
    }
}

fn push_pre_text(
    pre: &mut ActivePre,
    raw: &str,
    anchor: NodeAnchor,
    style: RunStyle,
    link: Option<LinkTarget>,
    is_note_ref: bool,
    budget: &mut Budget,
) -> Result<(), EpubError> {
    let normalized: String = raw.nfc().collect();
    let mut parts = normalized.split('\n').peekable();
    while let Some(part) = parts.next() {
        let part = part.strip_suffix('\r').unwrap_or(part);
        let cleaned: String = part
            .chars()
            .filter(|c| (!c.is_control() || *c == '\t') && !unsafe_bidi(*c))
            .collect();
        let expanded = cleaned.replace('\t', "    ");
        if pre.current_indent.is_none() {
            let leading = expanded.chars().take_while(|c| *c == ' ').count();
            let rest = expanded[leading..].to_owned();
            if !rest.is_empty() || parts.peek().is_some() {
                pre.current_indent = Some(leading.min(MAX_VERSE_INDENT));
            }
            if !rest.is_empty() {
                budget.charge_text(rest.len() + run_storage(&anchor, link.as_ref()))?;
                pre.current_runs.push(Run {
                    anchor: anchor.clone(),
                    text: rest,
                    style,
                    link: link.clone(),
                    is_note_ref,
                });
            }
        } else if !expanded.is_empty() {
            budget.charge_text(expanded.len() + run_storage(&anchor, link.as_ref()))?;
            pre.current_runs.push(Run {
                anchor: anchor.clone(),
                text: expanded,
                style,
                link: link.clone(),
                is_note_ref,
            });
        }
        if parts.peek().is_some() {
            budget.charge_text(size_of::<VerseLine>())?;
            pre.finish_line();
        }
    }
    Ok(())
}

impl ActivePre {
    fn finish_line(&mut self) {
        self.lines.push(VerseLine {
            indent: self
                .current_indent
                .take()
                .unwrap_or(0)
                .saturating_add(self.extra_indent)
                .min(MAX_VERSE_INDENT),
            runs: std::mem::take(&mut self.current_runs),
        });
    }
}

fn push_run(
    runs: &mut Vec<Run>,
    anchor: NodeAnchor,
    text: String,
    style: RunStyle,
    link: Option<LinkTarget>,
    is_note_ref: bool,
    budget: &mut Budget,
) -> Result<(), EpubError> {
    // Avoid double spaces across adjacent runs.
    let mut text = text;
    if runs
        .last()
        .is_some_and(|prev| prev.text.ends_with(' ') || prev.text.ends_with('\n'))
        && text.starts_with(' ')
    {
        text = text.trim_start_matches(' ').to_owned();
    }
    if text.is_empty() {
        return Ok(());
    }
    budget.charge_text(text.len())?;
    if let Some(prev) = runs.last_mut()
        && prev.anchor == anchor
        && prev.style == style
        && prev.link == link
        && prev.is_note_ref == is_note_ref
    {
        prev.text.push_str(&text);
        return Ok(());
    }
    budget.charge_text(run_storage(&anchor, link.as_ref()))?;
    runs.push(Run {
        anchor,
        text,
        style,
        link,
        is_note_ref,
    });
    Ok(())
}

fn run_storage(anchor: &NodeAnchor, link: Option<&LinkTarget>) -> usize {
    size_of::<Run>()
        + anchor.element_path.len() * size_of::<u32>()
        + link.map_or(0, |link| {
            link.path.len() + link.fragment.as_ref().map_or(0, String::len)
        })
}

fn trim_edge_spaces(runs: &mut Vec<Run>) {
    for run in &mut *runs {
        if !unicode_normalization::is_nfc(&run.text) {
            run.text = run.text.nfc().collect();
        }
    }
    while let Some(first) = runs.first_mut() {
        let trimmed = first.text.trim_start_matches(' ').to_owned();
        if trimmed.is_empty() {
            runs.remove(0);
        } else {
            first.text = trimmed;
            break;
        }
    }
    while let Some(last) = runs.last_mut() {
        let trimmed = last.text.trim_end_matches(' ').to_owned();
        if trimmed.is_empty() {
            runs.pop();
        } else {
            last.text = trimmed;
            break;
        }
    }
}

/// Normalize text to NFC, keep bidi text in logical order, collapse ASCII/Unicode
/// whitespace to single spaces, and strip control characters.
fn normalize_inline_text(input: &str, preserve_edge_space: bool) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.nfc() {
        if ch.is_control() {
            if matches!(ch, '\n' | '\r' | '\t') && !prev_space {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        if unsafe_bidi(ch) {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    if preserve_edge_space {
        out
    } else {
        out.trim().to_owned()
    }
}

fn unsafe_bidi(ch: char) -> bool {
    matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn append_inline_fragment(
    buf: &mut String,
    part: &str,
    budget: &mut Budget,
) -> Result<(), EpubError> {
    let clean = normalize_inline_text(part, true);
    let clean = if buf.is_empty() || buf.ends_with(' ') {
        clean.trim_start()
    } else {
        &clean
    };
    budget.charge_text(clean.len())?;
    buf.push_str(clean);
    Ok(())
}

fn push_table_space(table: &mut PendingTable, budget: &mut Budget) -> Result<(), EpubError> {
    if let Some(buf) = table.text_buffer() {
        append_inline_fragment(buf, " ", budget)?;
    }
    Ok(())
}

fn check_chapter_root(name: &[u8]) -> Result<(), EpubError> {
    if matches!(name, b"html" | b"svg") {
        Ok(())
    } else {
        Err(EpubError::Damaged(
            "EPUB chapter is neither XHTML nor SVG".into(),
        ))
    }
}

fn resolve_internal_link(
    chapter_path: &str,
    href: Option<&str>,
    archive_contains: &dyn Fn(&str) -> bool,
) -> Option<LinkTarget> {
    let href = href?.trim();
    if href.is_empty() {
        return None;
    }
    let (path, fragment) = resolve_relative_href(chapter_path, href).ok()?;
    if !archive_contains(&path) {
        return None;
    }
    Some(LinkTarget { path, fragment })
}

fn is_ignored_element(name: &[u8]) -> bool {
    matches!(
        name,
        b"head"
            | b"style"
            | b"script"
            | b"noscript"
            | b"form"
            | b"input"
            | b"button"
            | b"select"
            | b"textarea"
            | b"iframe"
            | b"object"
            | b"embed"
            | b"audio"
            | b"video"
            | b"source"
            | b"canvas"
    )
}

fn is_note_container(epub_type: &str, role: &str) -> bool {
    epub_type
        .split_whitespace()
        .any(|t| matches!(t, "footnote" | "endnote" | "note" | "rearnote"))
        || role
            .split_whitespace()
            .any(|r| matches!(r, "doc-footnote" | "doc-endnote" | "doc-note"))
}

fn is_noteref_anchor(epub_type: &str, role: &str) -> bool {
    epub_type.split_whitespace().any(|t| t == "noteref")
        || role.split_whitespace().any(|r| r == "doc-noteref")
}

fn is_verse_container(epub_type: &str, role: &str) -> bool {
    epub_type
        .split_whitespace()
        .any(|t| matches!(t, "poem" | "verse" | "stanza"))
        || role.split_whitespace().any(|r| r == "doc-poem")
}

#[cfg(test)]
mod rc36_chapter_tests {
    use super::*;

    fn parse_simple(body: &str) -> ChapterStream {
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body>{body}</body></html>"#
        );
        parse_xhtml_chapter("OEBPS/ch1.xhtml", &xhtml, false, &Default::default())
            .expect("parse chapter")
    }

    fn rows(body: &str) -> Vec<String> {
        rows_at(24, body)
    }

    fn rows_at(width: usize, body: &str) -> Vec<String> {
        use crate::epub::layout::{ChapterLayout, LayoutOptions};
        let layout =
            ChapterLayout::layout_chapter(&parse_simple(body), LayoutOptions::for_width(width))
                .unwrap();
        let row = |line: &crate::epub::layout::DisplayLine| {
            let text: String = line.spans.iter().map(|span| span.text.as_str()).collect();
            format!("{:indent$}{text}", "", indent = line.indent)
                .trim_end()
                .to_owned()
        };
        layout.lines.iter().map(row).collect()
    }

    #[test]
    fn a_later_paragraph_of_a_list_item_lines_up_with_the_first() {
        assert_eq!(
            rows(
                "<ol start=\"3\"><li><p>Oak</p><p>Grows slowly, over many years.</p>\
                 <ul><li>Acorn</li></ul>Falls in autumn.</li><li><p>Elm</p></li></ol><p>After.</p>"
            ),
            [
                "3. Oak",
                "",
                "   Grows slowly, over",
                "   many years.",
                "",
                "  • Acorn",
                "",
                "   Falls in autumn.",
                "",
                "4. Elm",
                "",
                "After.",
            ]
        );
    }

    #[test]
    fn a_later_paragraph_lines_up_on_a_page_that_is_hardly_wider() {
        assert_eq!(
            rows_at(4, "<ol><li><p>A</p><p>BC</p></li></ol>"),
            ["1. A", "", "   B", "  C"]
        );
    }

    #[test]
    fn a_note_inside_a_list_item_is_no_item_itself() {
        let ch = parse_simple(
            "<ol><li><p>Oak</p>\
             <aside role=\"doc-footnote\" id=\"n1\"><p>Quercus.</p>Loose.\
             <ul><li>Acorn</li></ul></aside><p>Tall.</p></li><li>Elm</li></ol>",
        );
        let kinds = |blocks: &[Block]| -> Vec<&'static str> {
            let kind = |b: &Block| match &b.kind {
                BlockKind::Paragraph { .. } => "words",
                BlockKind::ListItem { continued, .. } if *continued => "more of an item",
                BlockKind::ListItem { .. } => "item",
                _ => "other",
            };
            blocks.iter().map(kind).collect()
        };
        assert_eq!(kinds(&ch.notes[0].blocks), ["words", "words", "item"]);
        // The list goes on after it.
        assert_eq!(kinds(&ch.blocks), ["item", "more of an item", "item"]);
    }

    #[test]
    fn a_note_that_is_an_item_of_a_list_of_notes_is_a_paragraph() {
        let ch = parse_simple("<ol><li role=\"doc-footnote\" id=\"n1\"><p>Quercus.</p></li></ol>");
        assert!(
            matches!(ch.notes[0].blocks[0].kind, BlockKind::Paragraph { .. }),
            "{:?}",
            ch.notes
        );
    }

    #[test]
    fn a_quote_and_a_list_each_keep_their_own_paragraphs() {
        assert_eq!(
            rows("<blockquote><ul><li><p>Oak</p><p>Tall.</p></li></ul></blockquote>"),
            ["• Oak", "", "  Tall."]
        );
        let ch = parse_simple("<ul><li><p>Oak</p><blockquote><p>Said.</p></blockquote></li></ul>");
        assert!(matches!(
            ch.blocks[1].kind,
            BlockKind::BlockQuote { depth: 1, .. }
        ));
    }

    #[test]
    fn rc36_cr214_008_list_item_wrapping_paragraph_keeps_number() {
        let ch = parse_simple(r#"<ol start="3"><li><p>First</p></li></ol>"#);
        assert_eq!(ch.blocks.len(), 1);
        match &ch.blocks[0].kind {
            BlockKind::ListItem {
                ordered,
                number,
                runs,
                ..
            } => {
                assert!(*ordered);
                assert_eq!(*number, Some(3));
                assert_eq!(
                    runs.iter().map(|r| r.text.as_str()).collect::<String>(),
                    "First"
                );
            }
            other => panic!("expected ListItem, got {other:?}"),
        }
    }

    #[test]
    fn rc36_cr214_017_nested_figure_preserves_outer_figure_and_caption() {
        let ch = parse_simple(
            r#"<figure><img src="a.png" alt="Outer"/><figure><img src="b.png" alt="Inner"/><figcaption>Inner cap</figcaption></figure><figcaption>Outer cap</figcaption></figure>"#,
        );
        let figs: Vec<&FigureBlock> = ch
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Figure(f) => Some(f),
                _ => None,
            })
            .collect();
        assert_eq!(
            figs.len(),
            2,
            "expected both inner and outer figures, got {figs:?}"
        );
        assert!(
            figs.iter().any(|f| f.alt.as_deref() == Some("Outer")
                && f.caption
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>()
                    == "Outer cap"),
            "outer figure lost its image or caption: {figs:?}"
        );
        assert!(
            figs.iter().any(|f| f.alt.as_deref() == Some("Inner")
                && f.caption
                    .iter()
                    .map(|r| r.text.as_str())
                    .collect::<String>()
                    == "Inner cap"),
            "inner figure lost its image or caption: {figs:?}"
        );
        assert_eq!(
            figs[0].alt.as_deref(),
            Some("Outer"),
            "outer figure should precede inner figure in document order: {figs:?}"
        );
        assert_eq!(
            figs[1].alt.as_deref(),
            Some("Inner"),
            "inner figure should follow outer figure in document order: {figs:?}"
        );
    }

    #[test]
    fn rc36_cr214_018_header_only_table_is_not_dropped() {
        let ch = parse_simple(r#"<table><tr><th>High tide</th><th>Low tide</th></tr></table>"#);
        let table = ch.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Table(t) => Some(&t.rows),
            _ => None,
        });
        let rows = table.expect("header-only table should produce a Table block");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].fields.len(), 2);
        assert_eq!(rows[0].fields[0].value, "High tide");
        assert_eq!(rows[0].fields[1].value, "Low tide");
    }

    #[test]
    fn rc36_cr214_019_short_row_still_expires_later_column_rowspan() {
        let ch = parse_simple(
            r#"<table>
                <tr><td>A1</td><td>B1</td><td rowspan="2">C1-2</td></tr>
                <tr><td>A2</td></tr>
                <tr><td>A3</td><td>B3</td><td>C3</td></tr>
            </table>"#,
        );
        let rows = ch
            .blocks
            .iter()
            .find_map(|b| match &b.kind {
                BlockKind::Table(t) => Some(&t.rows),
                _ => None,
            })
            .expect("table block");
        assert_eq!(rows.len(), 3);
        let r3: Vec<&str> = rows[2].fields.iter().map(|c| c.value.as_str()).collect();
        assert_eq!(
            r3,
            vec!["A3", "B3", "C3"],
            "rowspan should not leak into row 3: {rows:?}"
        );
    }

    #[test]
    fn cr259_4955345408_indented_li_with_p_keeps_list_item_marker() {
        let ch = parse_simple(
            "<ol>
  <li>
    <p>First item</p>
  </li>
  <li>
    <p>Second item</p>
  </li>
</ol>",
        );
        assert_eq!(
            ch.blocks.len(),
            2,
            "expected 2 list items, got {:?}",
            ch.blocks
        );
        assert!(matches!(
            &ch.blocks[0].kind,
            BlockKind::ListItem {
                ordered: true,
                number: Some(1),
                runs,
                ..
            } if runs.iter().map(|r| r.text.as_str()).collect::<String>() == "First item"
        ));
        assert!(matches!(
            &ch.blocks[1].kind,
            BlockKind::ListItem {
                ordered: true,
                number: Some(2),
                runs,
                ..
            } if runs.iter().map(|r| r.text.as_str()).collect::<String>() == "Second item"
        ));
    }

    #[test]
    fn cr259_4957682839_paragraph_before_image_inside_figure_keeps_order() {
        let ch = parse_simple(
            r#"<figure>
                <p>Explanation before image</p>
                <img src="map.png" alt="Map"/>
                <figcaption>Figure 1</figcaption>
            </figure>"#,
        );
        assert_eq!(
            ch.blocks.len(),
            2,
            "expected paragraph then figure: {:?}",
            ch.blocks
        );
        assert!(
            matches!(
                &ch.blocks[0].kind,
                BlockKind::Paragraph { runs }
                    if runs.iter().map(|r| r.text.as_str()).collect::<String>() == "Explanation before image"
            ),
            "introductory paragraph must precede the figure block: {:?}",
            ch.blocks
        );
        assert!(
            matches!(
                &ch.blocks[1].kind,
                BlockKind::Figure(fig) if fig.alt.as_deref() == Some("Map")
            ),
            "figure block must follow the introductory paragraph: {:?}",
            ch.blocks
        );
    }

    #[test]
    fn cr259_4961674986_note_image_after_nested_figure_stays_in_note() {
        let ch = parse_simple(
            r#"<figure>
                <aside role="doc-footnote" id="n">
                    <figure><img src="a.png" alt="A"/></figure>
                    <img src="b.png" alt="B"/>
                </aside>
            </figure>"#,
        );
        let main_alts: Vec<Option<&str>> = ch
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Figure(fig) => Some(fig.alt.as_deref()),
                _ => None,
            })
            .collect();
        assert_eq!(
            main_alts,
            vec![None],
            "image inside note must not attach to outer main-chapter figure: {:?}",
            ch.blocks
        );
        let note = ch
            .notes
            .iter()
            .find(|n| n.id == "n")
            .expect("footnote n should be captured");
        let alts: Vec<Option<&str>> = note
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Figure(fig) => Some(fig.alt.as_deref()),
                _ => None,
            })
            .collect();
        assert_eq!(
            alts,
            vec![Some("A"), Some("B")],
            "both note images must remain in note n in order: {:?}",
            note.blocks
        );

        let ch_with_outer = parse_simple(
            r#"<figure>
                <aside role="doc-footnote" id="n">
                    <figure><img src="a.png" alt="A"/></figure>
                    <img src="b.png" alt="B"/>
                </aside>
                <img src="c.png" alt="C"/>
            </figure>"#,
        );
        let outer_alts: Vec<Option<&str>> = ch_with_outer
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Figure(fig) => Some(fig.alt.as_deref()),
                _ => None,
            })
            .collect();
        assert_eq!(
            outer_alts,
            vec![Some("C")],
            "outer main-chapter figure should still receive its own image: {:?}",
            ch_with_outer.blocks
        );
    }

    #[test]
    fn nrev_140_002_pre_image_splits_charge_cloned_anchor_budget() {
        let splits = r#"x<img src="a.png" alt="A"/>"#.repeat(10);

        let big_id = "a".repeat(512 * 1024);
        let big_xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><pre id="{big_id}">{splits}</pre></body></html>"#
        );
        let err = parse_xhtml_chapter("OEBPS/ch1.xhtml", &big_xhtml, false, &Default::default())
            .expect_err("512 KiB id split 10 times must exceed NormalizedItemBytes");
        assert!(
            matches!(
                err,
                EpubError::LimitExceeded(LimitKind::NormalizedItemBytes)
            ),
            "expected NormalizedItemBytes, got {err:?}"
        );

        let short_xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><pre id="code">{splits}</pre></body></html>"#
        );
        let ch = parse_xhtml_chapter("OEBPS/ch1.xhtml", &short_xhtml, false, &Default::default())
            .expect("short id with 10 splits should succeed");
        let pre_blocks = ch
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Preformatted { .. }))
            .count();
        assert_eq!(pre_blocks, 10, "expected 10 preformatted splits");
    }
}
