//! Graph traversal and Markdown rendering with single-visit canonicalization,
//! shared-block cross-references, and cycle-safe link rendering.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::fmt::Write as _;

use crate::graph::edges::{Direction, EdgeKind, EdgeRecord};
use crate::graph::fields::Value;
use crate::graph::items::{Item, ItemStatus, Parent, Placement, PlacementId};
use crate::graph::projection::{FieldRead, ProjectionError, ReadRevision};
use crate::graph::query::{CancelHandle, QueryDefinition, SavedDefinition, render_stable_query};
use crate::graph::taxonomy::TypeId;
use crate::graph::{Creation, Lifecycle};
use crate::model::NodeId;

use super::filenames::{FilenameAllocator, anchor_id, sanitize_link_label};
use super::{ExportError, ExportOptions, ExportSupplement, SourceCitation};

pub const INDEX_FILENAME: &str = "INDEX.md";
pub const UNFILED_FILENAME: &str = "unfiled.md";

#[derive(Clone, Debug)]
pub struct CanonicalLocation {
    pub filename: String,
    pub anchor: String,
    pub title: String,
    pub canonical_placement: Option<PlacementId>,
}

#[derive(Clone, Debug)]
pub struct RenderedFile {
    pub filename: String,
    pub root: Option<NodeId>,
    pub is_unfiled: bool,
    pub canonical_items: usize,
    pub contents: String,
}

#[derive(Clone, Debug, Default)]
pub struct RenderStats {
    pub canonical_items: usize,
    pub shared_references: usize,
    pub unfiled_items: usize,
    pub edges_rendered: usize,
    pub unresolved_targets: usize,
    pub cycles_broken: usize,
    pub unfiled_discovery_error: Option<String>,
}

#[derive(Debug)]
pub struct RenderOutput {
    pub files: Vec<RenderedFile>,
    pub stats: RenderStats,
}

#[derive(Clone, Debug)]
struct RootPagePlan {
    placement: Placement,
    filename: String,
    heading: String,
}

/// Plan and render all Markdown files from a pinned [`ReadRevision`].
///
/// Pass 1 discovers each reachable item at most once and assigns its canonical
/// file and placement. Pass 2 renders each canonical item once with its stable
/// anchor and turns every additional placement into a link without re-expanding
/// its children.
pub fn render_revision<R: ReadRevision>(
    read: &R,
    options: &ExportOptions,
    supplement: &ExportSupplement,
    cancel: &CancelHandle,
) -> Result<RenderOutput, ExportError> {
    check_cancel(cancel)?;
    let page_size = options.page_size.max(1);

    let mut canonical: BTreeMap<NodeId, CanonicalLocation> = BTreeMap::new();
    let mut allocator = FilenameAllocator::new();
    let mut root_plans: Vec<RootPagePlan> = Vec::new();
    let mut unfiled_roots: Vec<NodeId> = Vec::new();

    // Pass 1a: Root pages and their reachable descendants (visited at most once).
    let root_placements = all_children(read, Parent::Root, page_size, cancel)?;
    for placement in root_placements {
        check_cancel(cancel)?;
        let item_read = read.item(placement.child)?;
        let Some(item) = live_item(item_read.status, item_read.item) else {
            continue;
        };
        let heading = item_heading(placement.child, &item.body);
        let filename = allocator.allocate_page(placement.child, &heading);

        if let Entry::Vacant(slot) = canonical.entry(placement.child) {
            slot.insert(CanonicalLocation {
                filename: filename.clone(),
                anchor: anchor_id(placement.child),
                title: heading.clone(),
                canonical_placement: Some(placement.id),
            });
            discover_descendants(
                read,
                placement.child,
                &filename,
                page_size,
                &mut canonical,
                cancel,
            )?;
        }

        root_plans.push(RootPagePlan {
            placement,
            filename,
            heading,
        });
    }

    // Pass 1b: Unfiled roots and their reachable descendants (visited at most once).
    let mut unfiled_discovery_error: Option<String> = None;
    if options.include_unfiled {
        let mut candidate_unfiled = supplement.unfiled_roots.clone();
        let mut seen_unfiled: BTreeSet<NodeId> = candidate_unfiled.iter().copied().collect();
        match read.unfiled_roots() {
            Ok(ids) => {
                for id in ids {
                    if seen_unfiled.insert(id) {
                        candidate_unfiled.push(id);
                    }
                }
            }
            Err(err) => {
                unfiled_discovery_error = Some(err.to_string());
            }
        }
        for unfiled_id in candidate_unfiled {
            check_cancel(cancel)?;
            if canonical.contains_key(&unfiled_id) {
                continue;
            }
            let item_read = read.item(unfiled_id)?;
            let Some(item) = live_item(item_read.status, item_read.item) else {
                continue;
            };
            let heading = item_heading(unfiled_id, &item.body);
            canonical.insert(
                unfiled_id,
                CanonicalLocation {
                    filename: UNFILED_FILENAME.to_owned(),
                    anchor: anchor_id(unfiled_id),
                    title: heading,
                    canonical_placement: None,
                },
            );
            unfiled_roots.push(unfiled_id);
            discover_descendants(
                read,
                unfiled_id,
                UNFILED_FILENAME,
                page_size,
                &mut canonical,
                cancel,
            )?;
        }
    }

    // Pass 2: Render every file using the fixed canonical map.
    let mut stats = RenderStats {
        unfiled_discovery_error,
        ..RenderStats::default()
    };
    let mut expanded: BTreeSet<NodeId> = BTreeSet::new();
    let mut files: Vec<RenderedFile> = Vec::new();

    for plan in &root_plans {
        check_cancel(cancel)?;
        let mut out = String::new();
        let before_items = stats.canonical_items;
        render_root_page(
            read,
            plan,
            page_size,
            supplement,
            &canonical,
            &mut expanded,
            &mut stats,
            &mut out,
            cancel,
        )?;
        let file_items = stats.canonical_items.saturating_sub(before_items);
        files.push(RenderedFile {
            filename: plan.filename.clone(),
            root: Some(plan.placement.child),
            is_unfiled: false,
            canonical_items: file_items,
            contents: out,
        });
    }

    if !unfiled_roots.is_empty() {
        check_cancel(cancel)?;
        let mut out = String::new();
        let before_items = stats.canonical_items;
        render_unfiled_page(
            read,
            &unfiled_roots,
            page_size,
            supplement,
            &canonical,
            &mut expanded,
            &mut stats,
            &mut out,
            cancel,
        )?;
        let file_items = stats.canonical_items.saturating_sub(before_items);
        stats.unfiled_items = file_items;
        files.push(RenderedFile {
            filename: UNFILED_FILENAME.to_owned(),
            root: None,
            is_unfiled: true,
            canonical_items: file_items,
            contents: out,
        });
    }

    if options.include_index {
        check_cancel(cancel)?;
        let index_md = render_index(&root_plans, !unfiled_roots.is_empty(), &canonical);
        files.push(RenderedFile {
            filename: INDEX_FILENAME.to_owned(),
            root: None,
            is_unfiled: false,
            canonical_items: 0,
            contents: index_md,
        });
    }

    Ok(RenderOutput { files, stats })
}

fn discover_descendants<R: ReadRevision>(
    read: &R,
    root: NodeId,
    filename: &str,
    page_size: usize,
    canonical: &mut BTreeMap<NodeId, CanonicalLocation>,
    cancel: &CancelHandle,
) -> Result<(), ExportError> {
    // Push placements in reverse order and claim canonical ownership only when
    // popping, so DFS visits match rendered document order.
    let mut stack: Vec<Placement> = Vec::new();
    let root_children = all_children(read, Parent::Item(root), page_size, cancel)?;
    for placement in root_children.into_iter().rev() {
        stack.push(placement);
    }
    while let Some(placement) = stack.pop() {
        check_cancel(cancel)?;
        if canonical.contains_key(&placement.child) {
            continue;
        }
        let item_read = read.item(placement.child)?;
        let Some(item) = live_item(item_read.status, item_read.item) else {
            continue;
        };
        let title = item_heading(placement.child, &item.body);
        canonical.insert(
            placement.child,
            CanonicalLocation {
                filename: filename.to_owned(),
                anchor: anchor_id(placement.child),
                title,
                canonical_placement: Some(placement.id),
            },
        );
        let children = all_children(read, Parent::Item(placement.child), page_size, cancel)?;
        for child_placement in children.into_iter().rev() {
            if !canonical.contains_key(&child_placement.child) {
                stack.push(child_placement);
            }
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_root_page<R: ReadRevision>(
    read: &R,
    plan: &RootPagePlan,
    page_size: usize,
    supplement: &ExportSupplement,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    expanded: &mut BTreeSet<NodeId>,
    stats: &mut RenderStats,
    out: &mut String,
    cancel: &CancelHandle,
) -> Result<(), ExportError> {
    let root_id = plan.placement.child;
    let is_canonical = canonical
        .get(&root_id)
        .is_some_and(|loc| loc.canonical_placement == Some(plan.placement.id));

    if is_canonical && expanded.insert(root_id) {
        stats.canonical_items += 1;
        let anchor = anchor_id(root_id);
        let _ = writeln!(out, "<a id=\"{anchor}\"></a>");
        let _ = writeln!(out, "# {}\n", plan.heading);

        let item_read = read.item(root_id)?;
        if let Some(item) = item_read.item {
            write_root_body_continuation(out, root_id, &item);
            write_item_details(
                read,
                &item,
                &plan.filename,
                "",
                page_size,
                supplement,
                canonical,
                stats,
                out,
                cancel,
            )?;
        }

        render_subtree(
            read,
            root_id,
            &plan.filename,
            0,
            page_size,
            supplement,
            canonical,
            expanded,
            stats,
            out,
            cancel,
        )?;
    } else {
        stats.shared_references += 1;
        let _ = writeln!(out, "# {}\n", plan.heading);
        if let Some(loc) = canonical.get(&root_id) {
            let link = format_item_link(loc, &plan.filename);
            let _ = writeln!(out, "See {link} (shared block)");
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_unfiled_page<R: ReadRevision>(
    read: &R,
    unfiled_roots: &[NodeId],
    page_size: usize,
    supplement: &ExportSupplement,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    expanded: &mut BTreeSet<NodeId>,
    stats: &mut RenderStats,
    out: &mut String,
    cancel: &CancelHandle,
) -> Result<(), ExportError> {
    let _ = writeln!(out, "# Unfiled\n");
    for &id in unfiled_roots {
        check_cancel(cancel)?;
        if !expanded.insert(id) {
            continue;
        }
        let item_read = read.item(id)?;
        let Some(item) = live_item(item_read.status, item_read.item) else {
            continue;
        };
        stats.canonical_items += 1;
        write_canonical_bullet(
            read,
            &item,
            UNFILED_FILENAME,
            0,
            page_size,
            supplement,
            canonical,
            stats,
            out,
            cancel,
        )?;
        render_subtree(
            read,
            id,
            UNFILED_FILENAME,
            1,
            page_size,
            supplement,
            canonical,
            expanded,
            stats,
            out,
            cancel,
        )?;
    }
    Ok(())
}

struct OutlineFrame {
    item: NodeId,
    children: Vec<Placement>,
    next_idx: usize,
    depth: usize,
}

#[allow(clippy::too_many_arguments)]
fn render_subtree<R: ReadRevision>(
    read: &R,
    parent_id: NodeId,
    current_file: &str,
    initial_depth: usize,
    page_size: usize,
    supplement: &ExportSupplement,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    expanded: &mut BTreeSet<NodeId>,
    stats: &mut RenderStats,
    out: &mut String,
    cancel: &CancelHandle,
) -> Result<(), ExportError> {
    let initial_children = all_children(read, Parent::Item(parent_id), page_size, cancel)?;
    if initial_children.is_empty() {
        return Ok(());
    }

    let mut active_ancestors = BTreeSet::new();
    active_ancestors.insert(parent_id);

    let mut stack = vec![OutlineFrame {
        item: parent_id,
        children: initial_children,
        next_idx: 0,
        depth: initial_depth,
    }];

    while let Some(frame) = stack.last_mut() {
        check_cancel(cancel)?;
        if frame.next_idx >= frame.children.len() {
            let finished = frame.item;
            stack.pop();
            active_ancestors.remove(&finished);
            continue;
        }

        let placement = frame.children[frame.next_idx].clone();
        frame.next_idx += 1;
        let depth = frame.depth;
        let indent = "  ".repeat(depth);

        let Some(loc) = canonical.get(&placement.child) else {
            // Target item is deleted, pending, or missing; keep it readable without failing.
            let item_read = read.item(placement.child)?;
            let status_label = status_word(item_read.status);
            let external = placement.child.external_id();
            let _ = writeln!(
                out,
                "{indent}- Unresolved item: {external} ({status_label})"
            );
            stats.unresolved_targets += 1;
            continue;
        };

        let is_canonical_here = loc.canonical_placement == Some(placement.id);
        if is_canonical_here && expanded.insert(placement.child) {
            let item_read = read.item(placement.child)?;
            if let Some(item) = live_item(item_read.status, item_read.item) {
                stats.canonical_items += 1;
                write_canonical_bullet(
                    read,
                    &item,
                    current_file,
                    depth,
                    page_size,
                    supplement,
                    canonical,
                    stats,
                    out,
                    cancel,
                )?;
                let grandchildren =
                    all_children(read, Parent::Item(placement.child), page_size, cancel)?;
                if !grandchildren.is_empty() {
                    active_ancestors.insert(placement.child);
                    stack.push(OutlineFrame {
                        item: placement.child,
                        children: grandchildren,
                        next_idx: 0,
                        depth: depth + 1,
                    });
                }
            }
        } else {
            stats.shared_references += 1;
            let is_cycle = active_ancestors.contains(&placement.child);
            if is_cycle {
                stats.cycles_broken += 1;
            }
            let link = format_item_link(loc, current_file);
            if is_cycle {
                let _ = writeln!(out, "{indent}- See {link} (cyclic placement)");
            } else {
                let _ = writeln!(out, "{indent}- See {link} (shared block)");
            }
        }
    }

    Ok(())
}

fn write_root_body_continuation(out: &mut String, id: NodeId, item: &Item) {
    let mut lines = item.body.lines();
    match id {
        NodeId::Today(_) => {
            for line in lines {
                let _ = writeln!(out, "{line}");
            }
            if !item.body.is_empty() {
                out.push('\n');
            }
        }
        _ => {
            // If the body begins with a fenced code block, `item_heading` uses
            // the external ID instead, so keep the entire body intact.
            let first_non_empty = item.body.lines().find(|line| !line.trim().is_empty());
            if first_non_empty.is_some_and(is_code_fence_line) {
                let mut open_fence: Option<(u8, usize)> = None;
                let mut open_html: Option<OpenHtmlBlock> = None;
                let mut in_paragraph = false;
                for line in lines {
                    let _ = writeln!(out, "{line}");
                    if open_fence.is_none() {
                        if let Some(block) = open_html {
                            match block {
                                OpenHtmlBlock::UntilMarker(end_marker) => {
                                    if line.to_ascii_lowercase().contains(end_marker) {
                                        open_html = None;
                                    }
                                }
                                OpenHtmlBlock::UntilBlankLine => {
                                    if line.trim().is_empty() {
                                        open_html = None;
                                    }
                                }
                            }
                            in_paragraph = false;
                            continue;
                        }
                        if let Some(block) = html_block_start(line, in_paragraph) {
                            match block {
                                OpenHtmlBlock::UntilMarker(end_marker) => {
                                    if !line.to_ascii_lowercase().contains(end_marker) {
                                        open_html = Some(block);
                                    }
                                }
                                OpenHtmlBlock::UntilBlankLine => {
                                    open_html = Some(block);
                                }
                            }
                            in_paragraph = false;
                            continue;
                        }
                    }
                    let was_fenced = open_fence.is_some();
                    update_open_fence(&mut open_fence, line);
                    if was_fenced || open_fence.is_some() || line.trim().is_empty() {
                        in_paragraph = false;
                    } else {
                        in_paragraph = true;
                    }
                }
                if let Some((ch, min_len)) = open_fence {
                    let closing: String = std::iter::repeat_n(ch as char, min_len).collect();
                    let _ = writeln!(out, "{closing}");
                }
                if !item.body.is_empty() {
                    out.push('\n');
                }
                return;
            }
            // Skip the first non-empty line already used as the `# Heading`.
            let mut skipped_heading = false;
            let mut wrote_any = false;
            for line in &mut lines {
                if !skipped_heading {
                    if !line.trim().is_empty() {
                        skipped_heading = true;
                    }
                    continue;
                }
                let _ = writeln!(out, "{line}");
                wrote_any = true;
            }
            if wrote_any {
                out.push('\n');
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_canonical_bullet<R: ReadRevision>(
    read: &R,
    item: &Item,
    current_file: &str,
    depth: usize,
    page_size: usize,
    supplement: &ExportSupplement,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    stats: &mut RenderStats,
    out: &mut String,
    cancel: &CancelHandle,
) -> Result<(), ExportError> {
    let indent = "  ".repeat(depth);
    let anchor = anchor_id(item.id);
    let mut lines = item.body.lines();
    let first_line = lines.next().unwrap_or("");
    let _ = writeln!(out, "{indent}- <a id=\"{anchor}\"></a>{first_line}");
    for line in lines {
        let _ = writeln!(out, "{indent}  {line}");
    }
    write_item_details(
        read,
        item,
        current_file,
        &format!("{indent}  "),
        page_size,
        supplement,
        canonical,
        stats,
        out,
        cancel,
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_item_details<R: ReadRevision>(
    read: &R,
    item: &Item,
    current_file: &str,
    indent: &str,
    page_size: usize,
    supplement: &ExportSupplement,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    stats: &mut RenderStats,
    out: &mut String,
    cancel: &CancelHandle,
) -> Result<(), ExportError> {
    // 1. Concurrent text alternatives notice (never hide conflicts).
    if item.tokens.iter().any(|token| token.alternatives.len() > 1) {
        let _ = writeln!(out, "{indent}Note: Concurrent text alternatives exist.");
    }

    // 2. Tags (from supplement).
    if let Some(tags) = supplement.tags.get(&item.id) {
        for &tag_id in tags {
            let tag_name = resolve_node_label(read, tag_id, canonical, supplement)?;
            let _ = writeln!(out, "{indent}Tag: {tag_name}");
        }
    }

    // 3. Effective types (from ReadRevision).
    let types = read.effective_types(item.id)?;
    if !types.is_empty() {
        let mut names = Vec::with_capacity(types.len());
        for ty in types {
            names.push(resolve_type_label(read, ty, canonical, supplement)?);
        }
        let _ = writeln!(out, "{indent}Types: {}", names.join(", "));
    }

    // 4. Fields (from ReadRevision).
    let fields = read.fields(item.id)?;
    for field in &fields {
        write_field_read(
            out,
            indent,
            field,
            current_file,
            canonical,
            supplement,
            read,
        )?;
    }

    // 5. Source citation details and quote text (from supplement).
    if let Some(source) = supplement.sources.get(&item.id) {
        write_source_citation(out, indent, source);
    }

    // 6. Outgoing connections (from ReadRevision; never recursively expanded).
    let edges = all_outgoing_connections(read, item.id, page_size, cancel)?;
    for record in &edges {
        check_cancel(cancel)?;
        write_edge_record(
            out,
            indent,
            record,
            current_file,
            canonical,
            supplement,
            read,
            stats,
        )?;
    }

    // 7. Saved query (from supplement).
    if let Some(saved) = supplement.saved_queries.get(&item.id) {
        write_saved_query(out, indent, saved);
    }

    Ok(())
}

fn write_field_read<R: ReadRevision>(
    out: &mut String,
    indent: &str,
    field: &FieldRead,
    current_file: &str,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    supplement: &ExportSupplement,
    read: &R,
) -> Result<(), ExportError> {
    let mut rendered_values: Vec<String> = Vec::new();

    if !field.validation.agreed.is_empty() {
        for value in &field.validation.agreed {
            rendered_values.push(format_field_value(
                value,
                field,
                current_file,
                canonical,
                supplement,
                read,
            )?);
        }
        // Keep diagnosed invalid entries visible alongside agreed values
        // without duplicating values already rendered above.
        let diagnosed_entries: BTreeSet<_> = field
            .validation
            .diagnostics
            .iter()
            .filter_map(|diag| diag.entry)
            .collect();
        if !diagnosed_entries.is_empty() {
            for entry in &field.entries {
                if !diagnosed_entries.contains(&entry.id) {
                    continue;
                }
                for version in &entry.versions {
                    let Some(stored) = &version.value else {
                        continue;
                    };
                    let rendered = if let Some(typed) = &stored.typed {
                        Some(format_field_value(
                            typed,
                            field,
                            current_file,
                            canonical,
                            supplement,
                            read,
                        )?)
                    } else {
                        stored.original.clone()
                    };
                    if let Some(text) = rendered
                        && !rendered_values.contains(&text)
                    {
                        rendered_values.push(text);
                    }
                }
            }
        }
    } else {
        // Preserve raw or provisional values when validation has no agreed value
        // (for example, unparseable imports or unresolved conflicts).
        for entry in &field.entries {
            for version in &entry.versions {
                let Some(stored) = &version.value else {
                    continue;
                };
                if let Some(typed) = &stored.typed {
                    rendered_values.push(format_field_value(
                        typed,
                        field,
                        current_file,
                        canonical,
                        supplement,
                        read,
                    )?);
                } else if let Some(raw) = &stored.original {
                    rendered_values.push(raw.clone());
                }
            }
        }
    }

    if rendered_values.is_empty() && field.validation.diagnostics.is_empty() {
        return Ok(());
    }

    let name = &field.definition.name;
    let value_text = if rendered_values.is_empty() {
        "(empty)".to_owned()
    } else {
        rendered_values.join(", ")
    };

    if field.validation.diagnostics.is_empty() {
        let _ = writeln!(out, "{indent}{name}: {value_text}");
    } else {
        let diag_names: Vec<String> = field
            .validation
            .diagnostics
            .iter()
            .map(|diag| format!("{:?}", diag.kind))
            .collect();
        let _ = writeln!(
            out,
            "{indent}{name}: {value_text} [diagnostics: {}]",
            diag_names.join(", ")
        );
    }
    Ok(())
}

fn format_field_value<R: ReadRevision>(
    value: &Value,
    field: &FieldRead,
    current_file: &str,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    supplement: &ExportSupplement,
    read: &R,
) -> Result<String, ExportError> {
    Ok(match value {
        Value::Text(text) => text.clone(),
        Value::Number(num) => String::from(*num),
        Value::Date(date) => date.to_string(),
        Value::Url(url) => url.clone(),
        Value::Choice(choice_id) => field
            .definition
            .choice_label(choice_id)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{choice_id:?}")),
        Value::Link(target) => {
            if let Some(loc) = canonical.get(target) {
                format_item_link(loc, current_file)
            } else {
                format_unresolved_target(read, *target, supplement)?
            }
        }
        Value::FileHash(hash) => format!("sha256:{}", hex_bytes(hash)),
    })
}

fn write_source_citation(out: &mut String, indent: &str, source: &SourceCitation) {
    let mut parts: Vec<String> = Vec::new();
    if let Some(author) = source.author.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(author.trim().to_owned());
    }
    if let Some(title) = source.title.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(title.trim().to_owned());
    }
    if let Some(issued) = source.issued.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(format!("({})", issued.trim()));
    }
    if let Some(edition) = source.edition.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(edition.trim().to_owned());
    }
    if let Some(locator) = source.locator.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(locator.trim().to_owned());
    }

    if !parts.is_empty() {
        let _ = writeln!(out, "{indent}Source: {}", parts.join(", "));
    }
    if let Some(quote) = source.quote.as_deref().filter(|s| !s.trim().is_empty()) {
        for line in quote.lines() {
            let _ = writeln!(out, "{indent}> {line}");
        }
    }
    if let Some(reason) = source
        .unavailable_reason
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let _ = writeln!(out, "{indent}Source note: {}", reason.trim());
    }
}

#[allow(clippy::too_many_arguments)]
fn write_edge_record<R: ReadRevision>(
    out: &mut String,
    indent: &str,
    record: &EdgeRecord,
    current_file: &str,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    supplement: &ExportSupplement,
    read: &R,
    stats: &mut RenderStats,
) -> Result<(), ExportError> {
    if !record.is_live() {
        return Ok(());
    }
    stats.edges_rendered += 1;

    let kind_label = match record.edge.kind {
        EdgeKind::Plain => "Link".to_owned(),
        EdgeKind::Named(creation) => supplement
            .named_kinds
            .get(&creation)
            .cloned()
            .unwrap_or_else(|| format_creation_fallback(creation)),
    };

    let target_text = if let Some(loc) = canonical.get(&record.edge.to) {
        format_item_link(loc, current_file)
    } else {
        stats.unresolved_targets += 1;
        format_unresolved_target(read, record.edge.to, supplement)?
    };

    let mut suffix = String::new();
    if let Some(details) = record
        .edge
        .details
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        let _ = write!(suffix, " ({})", details.trim());
    }
    if record.has_conflicts() {
        suffix.push_str(" [has conflicts]");
    }

    let _ = writeln!(out, "{indent}{kind_label}: {target_text}{suffix}");
    Ok(())
}

fn write_saved_query(out: &mut String, indent: &str, saved: &SavedDefinition) {
    match &saved.definition {
        QueryDefinition::Advanced(query) => {
            let rendered = render_stable_query(query);
            let _ = writeln!(out, "{indent}Saved query: `{rendered}`");
        }
        QueryDefinition::Legacy(query) => {
            if let Ok(json) = serde_json::to_string(query) {
                let _ = writeln!(out, "{indent}Saved query: `{json}`");
            }
        }
    }
}

fn render_index(
    root_plans: &[RootPagePlan],
    has_unfiled: bool,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
) -> String {
    let mut out = String::from("# Brain Export\n\n");
    for plan in root_plans {
        let label = sanitize_link_label(&plan.heading);
        let label = if label.is_empty() {
            plan.placement.child.external_id()
        } else {
            label
        };
        if let Some(loc) = canonical.get(&plan.placement.child) {
            if loc.filename == plan.filename {
                let _ = writeln!(out, "- [{label}]({}#{})", plan.filename, loc.anchor);
            } else {
                let _ = writeln!(out, "- [{label}]({})", plan.filename);
            }
        } else {
            let _ = writeln!(out, "- [{label}]({})", plan.filename);
        }
    }
    if has_unfiled {
        let _ = writeln!(out, "- [Unfiled]({UNFILED_FILENAME})");
    }
    out
}

fn format_item_link(loc: &CanonicalLocation, current_file: &str) -> String {
    let label = sanitize_link_label(&loc.title);
    let label = if label.is_empty() {
        loc.anchor.clone()
    } else {
        label
    };
    if loc.filename == current_file {
        format!("[{label}](#{})", loc.anchor)
    } else {
        format!("[{label}]({}#{})", loc.filename, loc.anchor)
    }
}

fn format_unresolved_target<R: ReadRevision>(
    read: &R,
    target: NodeId,
    supplement: &ExportSupplement,
) -> Result<String, ExportError> {
    let item_read = read.item(target)?;
    let status = status_word(item_read.status);
    let external = target.external_id();
    let known_title = supplement
        .last_known_titles
        .get(&target)
        .cloned()
        .or_else(|| {
            item_read
                .item
                .as_ref()
                .map(|item| item_heading(target, &item.body))
        })
        .filter(|title| !title.trim().is_empty() && title != &external);

    Ok(match known_title {
        Some(title) => format!("Unresolved target: \"{title}\" ({external}, {status})"),
        None => format!("Unresolved target: {external} ({status})"),
    })
}

fn resolve_node_label<R: ReadRevision>(
    read: &R,
    id: NodeId,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    supplement: &ExportSupplement,
) -> Result<String, ExportError> {
    if let Some(loc) = canonical.get(&id) {
        return Ok(loc.title.clone());
    }
    if let NodeId::Builtin(builtin) = id {
        return Ok(builtin.name().to_owned());
    }
    let item_read = read.item(id)?;
    if let Some(item) = item_read.item {
        let heading = item_heading(id, &item.body);
        if !heading.trim().is_empty() {
            return Ok(heading);
        }
    }
    if let Some(title) = supplement.last_known_titles.get(&id) {
        return Ok(title.clone());
    }
    Ok(id.external_id())
}

fn resolve_type_label<R: ReadRevision>(
    read: &R,
    ty: TypeId,
    canonical: &BTreeMap<NodeId, CanonicalLocation>,
    supplement: &ExportSupplement,
) -> Result<String, ExportError> {
    let base = resolve_node_label(read, ty.item_id(), canonical, supplement)?;
    if ty.is_legacy_companion() {
        Ok(format!("{base} (legacy tag type)"))
    } else {
        Ok(base)
    }
}

fn code_fence_prefix(line: &str) -> Option<(u8, usize, &str)> {
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    if leading_spaces > 3 {
        return None;
    }
    let trimmed = &line[leading_spaces..];
    let ch = *trimmed.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == ch).count();
    if count < 3 {
        return None;
    }
    Some((ch, count, &trimmed[count..]))
}

fn update_open_fence(open_fence: &mut Option<(u8, usize)>, line: &str) {
    let Some((ch, count, rest)) = code_fence_prefix(line) else {
        return;
    };
    match *open_fence {
        None => {
            if ch != b'`' || !rest.contains('`') {
                *open_fence = Some((ch, count));
            }
        }
        Some((open_ch, min_len)) => {
            if ch == open_ch && count >= min_len && rest.trim().is_empty() {
                *open_fence = None;
            }
        }
    }
}

#[derive(Clone, Copy)]
enum OpenHtmlBlock {
    UntilMarker(&'static str),
    UntilBlankLine,
}

fn is_html_block_tag(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "base"
            | "basefont"
            | "blockquote"
            | "body"
            | "caption"
            | "center"
            | "col"
            | "colgroup"
            | "dd"
            | "details"
            | "dialog"
            | "dir"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "frame"
            | "frameset"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "head"
            | "header"
            | "hr"
            | "html"
            | "iframe"
            | "legend"
            | "li"
            | "link"
            | "main"
            | "menu"
            | "menuitem"
            | "nav"
            | "noframes"
            | "ol"
            | "optgroup"
            | "option"
            | "p"
            | "param"
            | "search"
            | "section"
            | "summary"
            | "table"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "title"
            | "tr"
            | "track"
            | "ul"
    )
}

fn is_valid_html_attributes(mut s: &str) -> bool {
    loop {
        let ws = s.bytes().take_while(|b| matches!(b, b' ' | b'\t')).count();
        s = &s[ws..];
        if s.is_empty() {
            return true;
        }
        // Must be separated from the tag name or previous attribute by whitespace.
        if ws == 0 {
            return false;
        }
        // Attribute name: starts with ASCII letter, '_', or ':'.
        let bytes = s.as_bytes();
        if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_' || bytes[0] == b':') {
            return false;
        }
        let name_len = bytes
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(**b, b'_' | b'.' | b':' | b'-'))
            .count();
        s = &s[name_len..];
        // Optional whitespace, '=', whitespace, value.
        let after_name = s.trim_start_matches([' ', '\t']);
        let Some(after_eq) = after_name.strip_prefix('=') else {
            continue;
        };
        let val = after_eq.trim_start_matches([' ', '\t']);
        if val.is_empty() {
            return false;
        }
        match val.as_bytes()[0] {
            b'"' => {
                let Some(end) = val[1..].find('"') else {
                    return false;
                };
                s = &val[1 + end + 1..];
            }
            b'\'' => {
                let Some(end) = val[1..].find('\'') else {
                    return false;
                };
                s = &val[1 + end + 1..];
            }
            _ => {
                let vlen = val
                    .bytes()
                    .take_while(|b| {
                        !matches!(
                            b,
                            b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b'=' | b'<' | b'>' | b'`'
                        )
                    })
                    .count();
                if vlen == 0 {
                    return false;
                }
                s = &val[vlen..];
            }
        }
    }
}

fn is_complete_html_tag_alone(trimmed: &str) -> bool {
    let Some(inner) = trimmed.strip_prefix('<') else {
        return false;
    };
    let (closing, rest) = match inner.strip_prefix('/') {
        Some(r) => (true, r),
        None => (false, inner),
    };
    let name_len = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'-')
        .count();
    if name_len == 0 || !rest.as_bytes()[0].is_ascii_alphabetic() {
        return false;
    }
    let after_name = rest[name_len..].trim_end_matches([' ', '\t']);
    if closing {
        return after_name.trim_start_matches([' ', '\t']) == ">";
    }
    let Some(before_close) = after_name.strip_suffix('>') else {
        return false;
    };
    let before_close = before_close.strip_suffix('/').unwrap_or(before_close);
    is_valid_html_attributes(before_close)
}

fn html_block_start(line: &str, in_paragraph: bool) -> Option<OpenHtmlBlock> {
    let leading_spaces = line.bytes().take_while(|&b| b == b' ').count();
    if leading_spaces > 3 {
        return None;
    }
    let trimmed = &line[leading_spaces..];
    if trimmed.starts_with("<!--") {
        return Some(OpenHtmlBlock::UntilMarker("-->"));
    }
    let lower = trimmed.to_ascii_lowercase();
    for (tag, end) in [
        ("<pre", "</pre>"),
        ("<script", "</script>"),
        ("<style", "</style>"),
        ("<textarea", "</textarea>"),
    ] {
        if let Some(rest) = lower.strip_prefix(tag)
            && (rest.is_empty()
                || rest.starts_with('>')
                || rest.starts_with(|c: char| c.is_ascii_whitespace()))
        {
            return Some(OpenHtmlBlock::UntilMarker(end));
        }
    }
    if let Some(after_lt) = lower.strip_prefix('<') {
        let after_slash = after_lt.strip_prefix('/').unwrap_or(after_lt);
        let name_len = after_slash
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric())
            .count();
        if name_len > 0 && is_html_block_tag(&after_slash[..name_len]) {
            let rest = &after_slash[name_len..];
            if rest.is_empty()
                || rest.starts_with('>')
                || rest.starts_with("/>")
                || rest.starts_with(|c: char| c.is_ascii_whitespace())
            {
                return Some(OpenHtmlBlock::UntilBlankLine);
            }
        }
    }
    if !in_paragraph && is_complete_html_tag_alone(trimmed) {
        return Some(OpenHtmlBlock::UntilBlankLine);
    }
    None
}

fn is_code_fence_line(line: &str) -> bool {
    code_fence_prefix(line).is_some()
}

fn item_heading(id: NodeId, body: &str) -> String {
    match id {
        NodeId::Today(date) => date.to_string(),
        NodeId::Builtin(tag) if body.trim().is_empty() => tag.name().to_owned(),
        _ => body
            .lines()
            .find(|line| !line.trim().is_empty())
            .filter(|line| !is_code_fence_line(line))
            .map(|line| line.trim().to_owned())
            .unwrap_or_else(|| id.external_id()),
    }
}

fn live_item(status: ItemStatus, item: Option<Item>) -> Option<Item> {
    match (status, item) {
        (ItemStatus::Live | ItemStatus::Unfiled, Some(item))
            if item.lifecycle == Lifecycle::Live =>
        {
            Some(item)
        }
        _ => None,
    }
}

fn status_word(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Live => "unplaced",
        ItemStatus::Unfiled => "unfiled",
        ItemStatus::Deleted => "deleted",
        ItemStatus::Pending => "pending",
        ItemStatus::Missing => "missing",
    }
}

fn format_creation_fallback(creation: Creation) -> String {
    format!(
        "relation-{:016x}-{:016x}-{}",
        creation.operation.clock, creation.operation.device, creation.slot
    )
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(HEX[(byte >> 4) as usize]));
        out.push(char::from(HEX[(byte & 0x0f) as usize]));
    }
    out
}

fn all_children<R: ReadRevision>(
    read: &R,
    parent: Parent,
    page_size: usize,
    cancel: &CancelHandle,
) -> Result<Vec<Placement>, ExportError> {
    let mut all = Vec::new();
    let mut cursor = None;
    loop {
        check_cancel(cancel)?;
        let page = read.children(parent, cursor.as_ref(), page_size)?;
        all.extend(page.rows);
        match page.next {
            Some(next) => cursor = Some(next),
            None => return Ok(all),
        }
    }
}

fn all_outgoing_connections<R: ReadRevision>(
    read: &R,
    item: NodeId,
    page_size: usize,
    cancel: &CancelHandle,
) -> Result<Vec<EdgeRecord>, ExportError> {
    let mut all = Vec::new();
    let mut cursor = None;
    loop {
        check_cancel(cancel)?;
        let page = read.connections(item, Direction::Outgoing, cursor.as_ref(), page_size)?;
        all.extend(page.rows);
        match page.next {
            Some(next) => cursor = Some(next),
            None => return Ok(all),
        }
    }
}

fn check_cancel(cancel: &CancelHandle) -> Result<(), ExportError> {
    if cancel.is_cancelled() {
        return Err(ExportError::Cancelled);
    }
    Ok(())
}

impl From<ProjectionError> for ExportError {
    fn from(err: ProjectionError) -> Self {
        match err {
            ProjectionError::Cancelled => Self::Cancelled,
            other => Self::Projection(other),
        }
    }
}

#[cfg(test)]
mod rc36_tests {
    use super::*;
    use crate::graph::items::{OrderKey, Position};
    use crate::graph::projection::{
        Delta, FactChange, GRAPH_PROJECTION_SCHEMA, ItemRead, Projection, ReferenceProjection,
        Revision,
    };
    use crate::graph::{Creation, GraphOpId, LibraryId, OperationId};
    use crate::model::OpId;

    fn note(clock: u64) -> NodeId {
        NodeId::Note(OpId { clock, device: 1 })
    }

    fn creation(clock: u64, slot: u32) -> Creation {
        Creation {
            operation: GraphOpId { clock, device: 1 },
            slot,
        }
    }

    fn revision(library: u64, clock: u64) -> Revision {
        let mut frontier = BTreeSet::new();
        if clock > 0 {
            frontier.insert(OperationId::Graph(GraphOpId { clock, device: 1 }));
        }
        Revision {
            library: LibraryId(library),
            frontier,
            schema: GRAPH_PROJECTION_SCHEMA,
        }
    }

    fn live_item_change(id: NodeId, body: &str) -> FactChange {
        FactChange::Item(
            id,
            Some(ItemRead {
                status: ItemStatus::Live,
                item: Some(Item {
                    id,
                    lifecycle: Lifecycle::Live,
                    body: body.to_owned(),
                    tokens: Vec::new(),
                }),
            }),
        )
    }

    fn placement_change(id_clock: u64, child: NodeId, parent: Parent, rank: u64) -> FactChange {
        let id = PlacementId::Created(creation(id_clock, 0));
        FactChange::Placement(
            id,
            Some(Placement {
                id,
                child,
                position: Position {
                    parent,
                    after: None,
                    order: OrderKey(vec![rank]),
                },
                lifecycle: Lifecycle::Live,
            }),
        )
    }

    #[test]
    fn rc36_cr250_070() {
        let root = note(1);
        let a = note(2);
        let b = note(3);
        let mut proj = ReferenceProjection::new(revision(1, 0));
        let delta = Delta {
            from: revision(1, 0),
            to: revision(1, 1),
            changes: vec![
                live_item_change(root, "Root"),
                live_item_change(a, "Alpha"),
                live_item_change(b, "Beta"),
                placement_change(10, root, Parent::Root, 1),
                placement_change(11, a, Parent::Item(root), 1),
                placement_change(12, b, Parent::Item(root), 2),
                placement_change(13, b, Parent::Item(a), 1),
            ],
        };
        proj.apply_delta(&delta).expect("apply delta");
        let read = proj.open_read().expect("open_read");
        let cancel = CancelHandle::default();
        let output = render_revision(
            &read,
            &ExportOptions::default(),
            &ExportSupplement::default(),
            &cancel,
        )
        .expect("render");
        let root_file = output
            .files
            .iter()
            .find(|f| f.root == Some(root))
            .expect("root file");
        let beta_anchor = format!("<a id=\"{}\"></a>Beta", anchor_id(b));
        let alpha_pos = root_file.contents.find("Alpha").expect("Alpha in output");
        let beta_canon_pos = root_file
            .contents
            .find(&beta_anchor)
            .expect("canonical Beta in output");
        let shared_pos = root_file
            .contents
            .find("shared block")
            .expect("shared block link for Beta");
        assert!(
            alpha_pos < beta_canon_pos && beta_canon_pos < shared_pos,
            "Beta must be canonical under Alpha before the later sibling link:\n{}",
            root_file.contents
        );
    }

    #[test]
    fn rc36_cr250_071() {
        let root = note(1);
        let child = note(2);
        let body = "```rust\nfn main() {}\n```";
        let mut proj = ReferenceProjection::new(revision(1, 0));
        let delta = Delta {
            from: revision(1, 0),
            to: revision(1, 1),
            changes: vec![
                live_item_change(root, body),
                live_item_change(child, "Child"),
                placement_change(10, root, Parent::Root, 1),
                placement_change(11, child, Parent::Item(root), 1),
            ],
        };
        proj.apply_delta(&delta).expect("apply delta");
        let read = proj.open_read().expect("open_read");
        let cancel = CancelHandle::default();
        let output = render_revision(
            &read,
            &ExportOptions::default(),
            &ExportSupplement::default(),
            &cancel,
        )
        .expect("render");
        let root_file = output
            .files
            .iter()
            .find(|f| f.root == Some(root))
            .expect("root file");
        assert!(
            !root_file.contents.contains("# ```"),
            "code fence must not be turned into heading:\n{}",
            root_file.contents
        );
        assert!(
            root_file.contents.contains("```rust\nfn main() {}\n```"),
            "full fenced code block must stay intact in body:\n{}",
            root_file.contents
        );
    }

    #[test]
    fn cr265_4972635433_closes_unfinished_body_fence_before_children() {
        let root = note(1);
        let child = note(2);
        let body = "```rust\nlet x = 1;";
        let mut proj = ReferenceProjection::new(revision(1, 0));
        let delta = Delta {
            from: revision(1, 0),
            to: revision(1, 1),
            changes: vec![
                live_item_change(root, body),
                live_item_change(child, "Child note"),
                placement_change(10, root, Parent::Root, 1),
                placement_change(11, child, Parent::Item(root), 1),
            ],
        };
        proj.apply_delta(&delta).expect("apply delta");
        let read = proj.open_read().expect("open_read");
        let cancel = CancelHandle::default();
        let output = render_revision(
            &read,
            &ExportOptions::default(),
            &ExportSupplement::default(),
            &cancel,
        )
        .expect("render");
        let root_file = output
            .files
            .iter()
            .find(|f| f.root == Some(root))
            .expect("root file");
        let fence_end = root_file
            .contents
            .find("```rust\nlet x = 1;\n```\n")
            .expect("unfinished body fence must be closed");
        let child_pos = root_file
            .contents
            .find("Child note")
            .expect("child bullet must be rendered");
        assert!(
            fence_end < child_pos,
            "closing fence must precede child bullet:\n{}",
            root_file.contents
        );
    }

    #[test]
    fn cr265_4973522816_ignores_literal_fence_inside_html_pre() {
        let root = note(1);
        let child = note(2);
        let body = "```rust\nlet x = 1;\n```\n\n<pre>\n```\n</pre>";
        let mut proj = ReferenceProjection::new(revision(1, 0));
        let delta = Delta {
            from: revision(1, 0),
            to: revision(1, 1),
            changes: vec![
                live_item_change(root, body),
                live_item_change(child, "Child note"),
                placement_change(10, root, Parent::Root, 1),
                placement_change(11, child, Parent::Item(root), 1),
            ],
        };
        proj.apply_delta(&delta).expect("apply delta");
        let read = proj.open_read().expect("open_read");
        let cancel = CancelHandle::default();
        let output = render_revision(
            &read,
            &ExportOptions::default(),
            &ExportSupplement::default(),
            &cancel,
        )
        .expect("render");
        let root_file = output
            .files
            .iter()
            .find(|f| f.root == Some(root))
            .expect("root file");
        assert!(
            !root_file.contents.contains("</pre>\n```"),
            "literal fence inside <pre> must not append a stray closing fence:\n{}",
            root_file.contents
        );
        assert!(
            root_file.contents.contains("Child note"),
            "child bullet must stay rendered after </pre>:\n{}",
            root_file.contents
        );
    }

    #[test]
    fn cr265_4974617498_ignores_literal_fence_inside_html_div_block() {
        let root = note(1);
        let child = note(2);
        let body = "```rust\nlet x = 1;\n```\n\n<div>\n```\n</div>\n\nAfter";
        let mut proj = ReferenceProjection::new(revision(1, 0));
        let delta = Delta {
            from: revision(1, 0),
            to: revision(1, 1),
            changes: vec![
                live_item_change(root, body),
                live_item_change(child, "Child note"),
                placement_change(10, root, Parent::Root, 1),
                placement_change(11, child, Parent::Item(root), 1),
            ],
        };
        proj.apply_delta(&delta).expect("apply delta");
        let read = proj.open_read().expect("open_read");
        let cancel = CancelHandle::default();
        let output = render_revision(
            &read,
            &ExportOptions::default(),
            &ExportSupplement::default(),
            &cancel,
        )
        .expect("render");
        let root_file = output
            .files
            .iter()
            .find(|f| f.root == Some(root))
            .expect("root file");
        assert!(
            !root_file.contents.contains("After\n```"),
            "literal fence inside <div> must not append a stray closing fence:\n{}",
            root_file.contents
        );
        assert!(
            root_file.contents.contains("Child note"),
            "child bullet must stay rendered outside code:\n{}",
            root_file.contents
        );
    }

    #[test]
    fn rc36_cr250_072() {
        use crate::graph::Version;
        use crate::graph::fields::{
            Diagnostic, DiagnosticKind, EntryId, FieldDefinition, FieldEntry, Restrictions,
            StoredValue, Validation, ValueKind,
        };
        use crate::model::FieldId;
        use chrono::NaiveDate;

        let item_id = note(1);
        let field_id = FieldId::Graph(creation(20, 0));
        let valid_entry_id = EntryId::Created(creation(21, 0));
        let bad_entry_id = EntryId::Created(creation(22, 0));
        let valid_date = NaiveDate::from_ymd_opt(2026, 5, 14).expect("valid date");

        let field = FieldRead {
            definition: FieldDefinition {
                id: field_id,
                name: "Dates".to_owned(),
                kind: ValueKind::Date,
                restrictions: Restrictions::default(),
                choices: Vec::new(),
                lifecycle: Lifecycle::Live,
            },
            bindings: Vec::new(),
            entries: vec![
                FieldEntry {
                    id: valid_entry_id,
                    item: item_id,
                    field: field_id,
                    versions: vec![Version {
                        origin: OperationId::Graph(creation(21, 0).operation),
                        value: Some(StoredValue {
                            typed: Some(Value::Date(valid_date)),
                            original: Some("2026-05-14".to_owned()),
                        }),
                    }],
                },
                FieldEntry {
                    id: bad_entry_id,
                    item: item_id,
                    field: field_id,
                    versions: vec![Version {
                        origin: OperationId::Graph(creation(22, 0).operation),
                        value: Some(StoredValue {
                            typed: None,
                            original: Some("spring 2026".to_owned()),
                        }),
                    }],
                },
            ],
            validation: Validation {
                agreed: vec![Value::Date(valid_date)],
                diagnostics: vec![Diagnostic {
                    item: item_id,
                    field: field_id,
                    entry: Some(bad_entry_id),
                    kind: DiagnosticKind::Unparseable,
                }],
            },
        };

        let proj = ReferenceProjection::new(revision(1, 0));
        let read = proj.open_read().expect("open_read");
        let mut out = String::new();
        write_field_read(
            &mut out,
            "",
            &field,
            "root.md",
            &BTreeMap::new(),
            &ExportSupplement::default(),
            &read,
        )
        .expect("write_field_read");

        assert!(
            out.contains("2026-05-14"),
            "valid agreed date must appear:\n{out}"
        );
        assert_eq!(
            out.matches("2026-05-14").count(),
            1,
            "valid agreed date must not be duplicated:\n{out}"
        );
        assert!(
            out.contains("spring 2026"),
            "diagnosed unparseable entry must appear alongside agreed values:\n{out}"
        );
    }

    #[test]
    fn rc36_cr250_073() {
        use crate::graph::projection::{edge_visits, placement_visits, reset_scan_counters};

        let n: usize = 300;
        let mut changes = Vec::with_capacity(n * 2);
        for i in 1..=n as u64 {
            let id = note(i);
            changes.push(live_item_change(id, &format!("Note {i}")));
            changes.push(placement_change(10_000 + i, id, Parent::Root, i));
        }

        let mut proj = ReferenceProjection::new(revision(1, 0));
        let delta = Delta {
            from: revision(1, 0),
            to: revision(1, 1),
            changes,
        };
        proj.apply_delta(&delta).expect("apply delta");
        let read = proj.open_read().expect("open_read");
        let cancel = CancelHandle::default();

        reset_scan_counters();
        let output = render_revision(
            &read,
            &ExportOptions::default(),
            &ExportSupplement::default(),
            &cancel,
        )
        .expect("render");
        let p_visits = placement_visits();
        let e_visits = edge_visits();

        assert_eq!(output.stats.canonical_items, n);
        // Without indexing, 300 flat roots cause 601 * 300 = 180,300 placement visits.
        // With parent/edge indexes, only root children (n) are visited.
        assert!(
            p_visits <= n * 4,
            "expected linear placement visits for {n} flat roots, got {p_visits}"
        );
        assert!(
            e_visits <= n * 4,
            "expected linear edge visits for {n} flat roots, got {e_visits}"
        );
    }

    #[test]
    fn cr265_4977214282_autolink_does_not_start_html_block() {
        assert!(!is_complete_html_tag_alone("<https://example.com>"));
        assert!(!is_complete_html_tag_alone("<user@example.com>"));
        assert!(is_complete_html_tag_alone("<span>"));
        assert!(is_complete_html_tag_alone("<span class=\"note\">"));
        assert!(is_complete_html_tag_alone("</span>"));
        assert!(is_complete_html_tag_alone("<custom-el data-x=1 />"));
        assert!(html_block_start("<https://example.com>", false).is_none());
    }

    #[test]
    fn cr265_4977214289_type7_html_does_not_interrupt_paragraph() {
        assert!(html_block_start("<span>", false).is_some());
        assert!(html_block_start("<span>", true).is_none());
        assert!(html_block_start("<div>", true).is_some());
        assert!(html_block_start("<pre>", true).is_some());
        let item = Item {
            id: NodeId::Builtin(crate::model::Builtin::Book),
            body: "```\na\n```\n\nParagraph\n<span>\n```\nb".to_owned(),
            lifecycle: Lifecycle::Live,
            tokens: Vec::new(),
        };
        let mut out = String::new();
        write_root_body_continuation(&mut out, item.id, &item);
        assert!(
            out.trim_end().ends_with("```"),
            "unfinished fence after inline <span> in paragraph must be closed: {out:?}"
        );
    }
}
