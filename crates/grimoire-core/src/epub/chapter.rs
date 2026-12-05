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
use super::xml::{BoundedXml, attr_local, local_name, resolve_general_ref, unescape_text};

/// Schema version stamped on every [`ChapterStream`] so anchors survive upgrades.
pub const CHAPTER_STREAM_VERSION: u32 = 1;

/// Maximum preserved leading-whitespace indent cells for verse/preformatted lines.
const MAX_VERSE_INDENT: usize = 16;

/// Stable structural anchor mapped back to the source XHTML element tree.
///
/// `element_path` records 1-based child element indices from the XHTML document
/// root (matching EPUB CFI structural steps), making positions deterministic
/// across repeated parses and terminal resizes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeAnchor {
    pub element_path: Vec<u32>,
    pub id: Option<String>,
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
        ordered: bool,
        number: Option<u64>,
        depth: usize,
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
#[derive(Clone, Debug, PartialEq, Eq)]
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
    caption_runs: Vec<Run>,
}

struct PendingNote {
    id: String,
    anchor: NodeAnchor,
    xml_depth: usize,
    blocks: Vec<Block>,
}

enum InlineTarget {
    Heading(u8),
    Paragraph,
    ListItem {
        ordered: bool,
        number: Option<u64>,
        depth: usize,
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
    parse_in_archive(chapter_path, xhtml, fixed_layout, &|path| {
        archive_entries.contains(path)
    })
}

pub(super) fn parse_in_archive(
    chapter_path: &str,
    xhtml: &str,
    fixed_layout: bool,
    archive_contains: &dyn Fn(&str) -> bool,
) -> Result<ChapterStream, EpubError> {
    let mut parser = BoundedXml::new(xhtml);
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
    let mut blockquote_depth = 0usize;
    let mut verse_depth = 0usize;

    let mut active_block: Option<ActiveBlock> = None;
    let mut active_pre: Option<ActivePre> = None;
    let mut active_table: Option<PendingTable> = None;
    let mut active_figure: Option<PendingFigure> = None;
    let mut active_note: Option<PendingNote> = None;

    let mut figure_counter = 0usize;
    let mut blocks: Vec<Block> = Vec::new();
    let mut notes: Vec<NoteTarget> = Vec::new();
    let mut ids: HashMap<String, NodeAnchor> = HashMap::new();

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
                        ordered,
                        number,
                        depth,
                    } => BlockKind::ListItem {
                        ordered,
                        number,
                        depth,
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
                pre.lines.push(VerseLine {
                    indent: pre
                        .current_indent
                        .unwrap_or(0)
                        .saturating_add(pre.extra_indent)
                        .min(MAX_VERSE_INDENT),
                    runs: pre.current_runs,
                });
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

                if ignore_depth.is_some() {
                    continue;
                }
                if is_ignored_element(name) {
                    ignore_depth = Some(xml_depth);
                    continue;
                }

                if name == b"body" {
                    in_body = true;
                    seen_body = true;
                    continue;
                }
                if !in_body && seen_body {
                    continue;
                }

                let elem_id = attr_local(&e, b"id")?.filter(|s| !s.trim().is_empty());
                let anchor = NodeAnchor {
                    element_path: elem_path.clone(),
                    id: elem_id.clone(),
                };
                if let Some(ref id_val) = elem_id {
                    budget.charge_link_or_id()?;
                    ids.entry(id_val.clone()).or_insert_with(|| anchor.clone());
                }

                // Detect EPUB semantics or DPUB-ARIA note containers (including WrOS exported notes).
                let epub_type = attr_local(&e, b"type")?.unwrap_or_default();
                let role = attr_local(&e, b"role")?.unwrap_or_default();
                if active_note.is_none() && is_note_container(&epub_type, &role) {
                    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                    let note_id = elem_id
                        .clone()
                        .unwrap_or_else(|| format!("note-{}", notes.len() + 1));
                    active_note = Some(PendingNote {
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
                    });
                    continue;
                }
                if let Some(table) = active_table.as_mut() {
                    match name {
                        b"caption" => {
                            table.in_caption = true;
                            table.caption_buf.clear();
                        }
                        b"tr" => {
                            table.current_row = Some(Vec::new());
                        }
                        b"th" | b"td" => {
                            table.cell_count += 1;
                            if table.cell_count > MAX_TABLE_CELLS {
                                return Err(EpubError::LimitExceeded(LimitKind::TableCells));
                            }
                            let colspan = attr_local(&e, b"colspan")?
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .filter(|&n| n >= 1)
                                .unwrap_or(1)
                                .min(64);
                            let rowspan = attr_local(&e, b"rowspan")?
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .filter(|&n| n >= 1)
                                .unwrap_or(1)
                                .min(64);
                            let headers_attr = attr_local(&e, b"headers")?
                                .map(|h| h.split_whitespace().map(str::to_owned).collect())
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
                    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                    figure_counter += 1;
                    let figure_id = elem_id.unwrap_or_else(|| format!("fig-{figure_counter}"));
                    active_figure = Some(PendingFigure {
                        anchor,
                        figure_id,
                        image_path: None,
                        alt: None,
                        in_caption: false,
                        caption_runs: Vec::new(),
                    });
                    continue;
                }
                if name == b"figcaption"
                    && let Some(fig) = active_figure.as_mut()
                {
                    fig.in_caption = true;
                    continue;
                }

                // Inline/embedded images inside `<figure>` or standalone (`<img>` or SVG `<image>`).
                if name == b"img" || name == b"image" {
                    handle_image_element(
                        &e,
                        chapter_path,
                        archive_contains,
                        anchor,
                        &mut figure_counter,
                        &mut active_figure,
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
                            lines: Vec::new(),
                            current_indent: None,
                            current_runs: Vec::new(),
                            extra_indent: verse_depth.saturating_mul(2).min(MAX_VERSE_INDENT),
                        });
                    }
                    if is_verse_container(&epub_type, &role) {
                        verse_depth += 1;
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
                        } else if active_figure.as_ref().is_none_or(|f| !f.in_caption) {
                            flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                            let target = if blockquote_depth > 0 {
                                InlineTarget::BlockQuote {
                                    depth: blockquote_depth,
                                }
                            } else {
                                InlineTarget::Paragraph
                            };
                            active_block = Some(ActiveBlock {
                                anchor,
                                target,
                                runs: Vec::new(),
                            });
                        }
                    }
                    b"blockquote" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                        blockquote_depth += 1;
                    }
                    b"ol" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        let start = attr_local(&e, b"start")?
                            .and_then(|v| v.trim().parse::<u64>().ok())
                            .unwrap_or(1);
                        list_stack.push(ListState {
                            ordered: true,
                            next_number: start,
                        });
                    }
                    b"ul" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        list_stack.push(ListState {
                            ordered: false,
                            next_number: 1,
                        });
                    }
                    b"li" => {
                        flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        let depth = list_stack.len().saturating_sub(1);
                        let (ordered, number) = if let Some(top) = list_stack.last_mut() {
                            if top.ordered {
                                let explicit = attr_local(&e, b"value")?
                                    .and_then(|v| v.trim().parse::<u64>().ok());
                                let num = explicit.unwrap_or(top.next_number);
                                top.next_number = num.saturating_add(1);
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
                                ordered,
                                number,
                                depth,
                            },
                            runs: Vec::new(),
                        });
                    }
                    b"strong" | b"b" => strong_depth += 1,
                    b"em" | b"i" | b"cite" => emphasis_depth += 1,
                    b"a" => {
                        let href = attr_local(&e, b"href")?;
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
                if is_ignored_element(name) {
                    continue;
                }

                let elem_id = attr_local(&e, b"id")?.filter(|s| !s.trim().is_empty());
                let anchor = NodeAnchor {
                    element_path: empty_path,
                    id: elem_id.clone(),
                };
                if let Some(ref id_val) = elem_id {
                    budget.charge_link_or_id()?;
                    ids.entry(id_val.clone()).or_insert_with(|| anchor.clone());
                }

                if name == b"img" || name == b"image" {
                    handle_image_element(
                        &e,
                        chapter_path,
                        archive_contains,
                        anchor,
                        &mut figure_counter,
                        &mut active_figure,
                        &mut active_block,
                        &mut active_pre,
                        &mut active_note,
                        &mut blocks,
                        &mut budget,
                    )?;
                } else if name == b"br" {
                    if let Some(pre) = active_pre.as_mut() {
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
                        budget.charge_text(1)?;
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
            ev @ (Event::Text(_) | Event::GeneralRef(_)) => {
                if ignore_depth.is_some() || (!in_body && seen_body) {
                    continue;
                }
                let unescaped = match ev {
                    Event::Text(t) => {
                        let raw = std::str::from_utf8(t.as_ref())
                            .map_err(|_| EpubError::Damaged("non-UTF-8 XHTML text".into()))?;
                        unescape_text(raw)?.into_owned()
                    }
                    Event::GeneralRef(r) => resolve_general_ref(&r)?,
                    _ => unreachable!(),
                };

                if let Some(table) = active_table.as_mut() {
                    let clean = normalize_inline_text(&unescaped, false);
                    if !clean.is_empty() {
                        budget.charge_text(clean.len())?;
                        if table.in_caption {
                            append_spaced(&mut table.caption_buf, &clean);
                        } else if let Some(cell) = table.current_cell.as_mut() {
                            append_spaced(&mut cell.text, &clean);
                        }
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
                if text.is_empty() {
                    continue;
                }

                if let Some(fig) = active_figure.as_mut()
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
                    let target = if blockquote_depth > 0 {
                        InlineTarget::BlockQuote {
                            depth: blockquote_depth,
                        }
                    } else {
                        InlineTarget::Paragraph
                    };
                    active_block = Some(ActiveBlock {
                        anchor: anchor.clone(),
                        target,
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

                if let Some(ref note) = active_note
                    && xml_depth == note.xml_depth
                {
                    flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                    flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                    if let Some(done) = active_note.take() {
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
                            if let Some(cell) = table.current_cell.take()
                                && let Some(row) = table.current_row.as_mut()
                            {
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
                        if let Some(mut fig) = active_figure.take() {
                            trim_edge_spaces(&mut fig.caption_runs);
                            push_block(
                                Block {
                                    anchor: fig.anchor,
                                    kind: BlockKind::Figure(FigureBlock {
                                        figure_id: fig.figure_id,
                                        image_path: fig.image_path,
                                        caption: fig.caption_runs,
                                        alt: fig.alt,
                                    }),
                                },
                                &mut active_note,
                                &mut blocks,
                            );
                        }
                    }
                    b"figcaption" => {
                        if let Some(fig) = active_figure.as_mut() {
                            fig.in_caption = false;
                        }
                    }
                    b"pre" => {
                        flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                    }
                    b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" | b"p" | b"li" => {
                        if active_pre.is_none() {
                            flush_active_block(&mut active_block, &mut active_note, &mut blocks);
                        } else if name == b"p"
                            && let Some(pre) = active_pre.as_mut()
                            && (!pre.current_runs.is_empty() || pre.current_indent.is_some())
                        {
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
                    b"a" => {
                        if active_link
                            .as_ref()
                            .is_some_and(|(d, _, _)| *d == xml_depth)
                        {
                            active_link = None;
                        }
                    }
                    _ => {
                        if verse_depth > 0 && matches!(name, b"div" | b"section") {
                            verse_depth = verse_depth.saturating_sub(1);
                            if verse_depth == 0 {
                                flush_active_pre(&mut active_pre, &mut active_note, &mut blocks);
                            }
                        }
                    }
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

    Ok(ChapterStream {
        version: CHAPTER_STREAM_VERSION,
        path: chapter_path.to_owned(),
        layout,
        blocks,
        notes,
        ids,
    })
}

#[allow(clippy::too_many_arguments)]
fn handle_image_element(
    e: &quick_xml::events::BytesStart<'_>,
    chapter_path: &str,
    archive_contains: &dyn Fn(&str) -> bool,
    anchor: NodeAnchor,
    figure_counter: &mut usize,
    active_figure: &mut Option<PendingFigure>,
    active_block: &mut Option<ActiveBlock>,
    active_pre: &mut Option<ActivePre>,
    active_note: &mut Option<PendingNote>,
    blocks: &mut Vec<Block>,
    budget: &mut Budget,
) -> Result<(), EpubError> {
    let raw_src = attr_local(e, b"src")?.or(attr_local(e, b"href")?);
    let local_image = raw_src.as_deref().and_then(|src| {
        let (path, _) = resolve_relative_href(chapter_path, src).ok()?;
        archive_contains(&path).then_some(path)
    });
    let alt = attr_local(e, b"alt")?
        .map(|a| normalize_inline_text(&a, false))
        .filter(|a| !a.is_empty());
    if let Some(ref a) = alt {
        budget.charge_text(a.len())?;
    }

    if let Some(fig) = active_figure.as_mut() {
        if fig.image_path.is_none() {
            fig.image_path = local_image;
        }
        if fig.alt.is_none() {
            fig.alt = alt;
        }
        return Ok(());
    }

    // Standalone image outside `<figure>`.
    if let Some(blk) = active_block.take() {
        let mut runs = blk.runs;
        trim_edge_spaces(&mut runs);
        if !runs.is_empty() {
            let kind = match blk.target {
                InlineTarget::Heading(level) => BlockKind::Heading { level, runs },
                InlineTarget::Paragraph => BlockKind::Paragraph { runs },
                InlineTarget::ListItem {
                    ordered,
                    number,
                    depth,
                } => BlockKind::ListItem {
                    ordered,
                    number,
                    depth,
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
    if let Some(pre) = active_pre.take()
        && !pre.lines.is_empty()
    {
        let b = Block {
            anchor: pre.anchor,
            kind: BlockKind::Preformatted { lines: pre.lines },
        };
        if let Some(note) = active_note.as_mut() {
            note.blocks.push(b);
        } else {
            blocks.push(b);
        }
    }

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
    // Track header texts by explicit id and by column index, expanding colspan/rowspan.
    let mut header_by_id: HashMap<String, String> = HashMap::new();
    let mut col_headers: Vec<Option<String>> = Vec::new();
    let mut active_rowspans: Vec<(usize, String, bool)> = Vec::new(); // (remaining, text, is_header)
    let mut complex = false;
    let mut out_rows: Vec<TableRow> = Vec::new();

    for raw_row in table.rows {
        let mut expanded: Vec<(bool, Vec<String>, String)> = Vec::new();
        let mut col = 0usize;

        let drain_rowspans =
            |col: &mut usize,
             active: &mut Vec<(usize, String, bool)>,
             expanded: &mut Vec<(bool, Vec<String>, String)>| {
                while *col < active.len() && active[*col].0 > 0 {
                    active[*col].0 -= 1;
                    expanded.push((active[*col].2, Vec::new(), active[*col].1.clone()));
                    *col += 1;
                }
            };

        for cell in raw_row {
            drain_rowspans(&mut col, &mut active_rowspans, &mut expanded);
            let text = cell.text.trim().to_owned();
            if cell.colspan > 1 || cell.rowspan > 1 {
                complex = true;
            }
            if cell.is_header
                && let Some(id) = cell.id
                && !text.is_empty()
            {
                header_by_id.insert(id, text.clone());
            }
            for offset in 0..cell.colspan {
                let target_col = col + offset;
                if active_rowspans.len() <= target_col {
                    active_rowspans.resize(target_col + 1, (0, String::new(), false));
                }
                if cell.rowspan > 1 {
                    active_rowspans[target_col] = (cell.rowspan - 1, text.clone(), cell.is_header);
                }
                expanded.push((cell.is_header, cell.headers_attr.clone(), text.clone()));
            }
            col += cell.colspan;
        }
        drain_rowspans(&mut col, &mut active_rowspans, &mut expanded);

        let all_headers = !expanded.is_empty() && expanded.iter().all(|(is_h, _, _)| *is_h);
        if all_headers {
            if col_headers.len() < expanded.len() {
                col_headers.resize(expanded.len(), None);
            }
            for (idx, (_, _, text)) in expanded.into_iter().enumerate() {
                if !text.is_empty() {
                    col_headers[idx] = Some(text);
                }
            }
            continue;
        }

        let mut fields = Vec::with_capacity(expanded.len());
        for (idx, (_, headers_attr, value)) in expanded.into_iter().enumerate() {
            let explicit_header = if !headers_attr.is_empty() {
                let joined: Vec<&str> = headers_attr
                    .iter()
                    .filter_map(|id| header_by_id.get(id).map(String::as_str))
                    .collect();
                (!joined.is_empty()).then(|| joined.join(" / "))
            } else {
                None
            };
            let header = explicit_header.or_else(|| col_headers.get(idx).cloned().flatten());
            if let Some(ref h) = header {
                budget.charge_text(h.len())?;
            }
            budget.charge_text(value.len())?;
            fields.push(TableField { header, value });
        }
        if !fields.is_empty() {
            out_rows.push(TableRow { fields });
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
            .filter(|c| !c.is_control() || *c == '\t')
            .collect();
        let expanded = cleaned.replace('\t', "    ");
        if pre.current_indent.is_none() {
            let leading = expanded.chars().take_while(|c| *c == ' ').count();
            let rest = expanded[leading..].to_owned();
            if !rest.is_empty() || parts.peek().is_some() {
                pre.current_indent = Some(leading.min(MAX_VERSE_INDENT));
            }
            if !rest.is_empty() {
                budget.charge_text(rest.len())?;
                pre.current_runs.push(Run {
                    anchor: anchor.clone(),
                    text: rest,
                    style,
                    link: link.clone(),
                    is_note_ref,
                });
            }
        } else if !expanded.is_empty() {
            budget.charge_text(expanded.len())?;
            pre.current_runs.push(Run {
                anchor: anchor.clone(),
                text: expanded,
                style,
                link: link.clone(),
                is_note_ref,
            });
        }
        if parts.peek().is_some() {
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
    Ok(())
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
        prev.text = prev.text.nfc().collect();
        return Ok(());
    }
    runs.push(Run {
        anchor,
        text,
        style,
        link,
        is_note_ref,
    });
    Ok(())
}

fn trim_edge_spaces(runs: &mut Vec<Run>) {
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

fn append_spaced(buf: &mut String, part: &str) {
    if !buf.is_empty() && !buf.ends_with(' ') && !part.starts_with(' ') {
        buf.push(' ');
    }
    buf.push_str(part);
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
