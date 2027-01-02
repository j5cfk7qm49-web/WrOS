//! Bounded transactions against the current user's sway process.
use std::io::{self, Read, Write};
use std::mem::{offset_of, size_of};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::app::layout::{Layout, Node as LayoutNode, Orientation, ViewRect};
use crate::app::outline::DeskView;

pub const PRIMARY: &str = "wros.grimoire";
pub const VIEW_IDS: [&str; 4] = [
    "wros.grimoire",
    "wros.grimoire.view-1",
    "wros.grimoire.view-2",
    "wros.grimoire.view-3",
];
const MAGIC: &[u8; 6] = b"i3-ipc";
const MAX_REPLY: usize = 2 * 1024 * 1024;
const COMMAND: u32 = 0;
const GET_TREE: u32 = 4;
const DEADLINE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Node {
    id: u64,
    pid: Option<u32>,
    app_id: Option<String>,
    name: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    layout: String,
    focused: bool,
    fullscreen_mode: u8,
    rect: Rect,
    nodes: Vec<Node>,
    floating_nodes: Vec<Node>,
}

#[derive(Clone, Debug)]
pub struct Tiles {
    pub slots: Vec<Rect>,
    pub focus: usize,
    pub total: Rect,
    pub outputs: Vec<Output>,
    /// The output the views are on.
    pub on: String,
}

pub enum Arrange {
    Layout(Layout, Option<usize>),
    /// One view, over the whole screen or between the bars.
    Solo {
        fullscreen: bool,
        /// Which screen, if that was chosen.
        screen: Option<String>,
    },
}

/// Names the check that failed (its line in this file), so the journal says why.
#[track_caller]
fn failure() -> io::Error {
    let at = std::panic::Location::caller();
    io::Error::other(format!("unexpected sway layout (sway.rs:{})", at.line()))
}

struct Connection {
    socket: UnixStream,
    deadline: Instant,
}

impl Connection {
    fn timeout(&self) -> io::Result<Duration> {
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            Err(io::ErrorKind::TimedOut.into())
        } else {
            Ok(remaining)
        }
    }

    fn read_exact(&mut self, mut bytes: &mut [u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            self.socket.set_read_timeout(Some(self.timeout()?))?;
            let n = self.socket.read(bytes)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            bytes = &mut bytes[n..];
        }
        Ok(())
    }

    fn request(&mut self, kind: u32, content: &str) -> io::Result<Vec<u8>> {
        let mut packet = Vec::with_capacity(14 + content.len());
        packet.extend_from_slice(MAGIC);
        packet.extend_from_slice(
            &u32::try_from(content.len())
                .map_err(io::Error::other)?
                .to_le_bytes(),
        );
        packet.extend_from_slice(&kind.to_le_bytes());
        packet.extend_from_slice(content.as_bytes());
        let mut sent = 0;
        while sent < packet.len() {
            self.socket.set_write_timeout(Some(self.timeout()?))?;
            let n = self.socket.write(&packet[sent..])?;
            if n == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            sent += n;
        }
        let mut header = [0; 14];
        self.read_exact(&mut header)?;
        let len = u32::from_le_bytes(header[6..10].try_into().map_err(io::Error::other)?) as usize;
        if &header[..6] != MAGIC || header[10..] != kind.to_le_bytes() || len > MAX_REPLY {
            return Err(failure());
        }
        let mut reply = vec![0; len];
        self.read_exact(&mut reply)?;
        Ok(reply)
    }

    fn tree(&mut self) -> io::Result<Node> {
        serde_json::from_slice(&self.request(GET_TREE, "")?).map_err(io::Error::other)
    }

    fn command(&mut self, command: &str) -> io::Result<()> {
        #[derive(Deserialize)]
        struct Reply {
            success: bool,
            #[serde(default)]
            error: Option<String>,
        }
        let reply: Vec<Reply> =
            serde_json::from_slice(&self.request(COMMAND, command)?).map_err(io::Error::other)?;
        if reply.is_empty() || !reply.iter().all(|reply| reply.success) {
            // Say which command sway refused and why: the journal is all a VM run leaves.
            let why = reply
                .iter()
                .find_map(|reply| reply.error.as_deref())
                .unwrap_or("no reply");
            return Err(io::Error::other(format!("sway refused `{command}`: {why}")));
        }
        Ok(())
    }
}

fn locate<'a>(node: &'a Node, pid: u32, app: &str, found: &mut Vec<&'a Node>) {
    if node.pid == Some(pid) && node.app_id.as_deref() == Some(app) && node.id != 0 {
        found.push(node);
    }
    for child in node.nodes.iter().chain(&node.floating_nodes) {
        locate(child, pid, app, found);
    }
}

fn one<'a>(tree: &'a Node, app: &str) -> io::Result<&'a Node> {
    let mut found = Vec::new();
    locate(tree, std::process::id(), app, &mut found);
    match found.as_slice() {
        [node] => Ok(node),
        _ => Err(failure()),
    }
}

fn collect_outputs(node: &Node, out: &mut Vec<Output>) {
    if node.kind == "output"
        && let Some(name) = &node.name
        && name != "__i3"
        && node.rect.width > 0
        && node.rect.height > 0
    {
        out.push((name.clone(), node.rect.width, node.rect.height));
        return;
    }
    for child in &node.nodes {
        collect_outputs(child, out);
    }
}

/// The name of the output that holds this window.
fn output_of(node: &Node, id: u64) -> Option<&str> {
    fn holds(node: &Node, id: u64) -> bool {
        let mut inside = node.nodes.iter().chain(&node.floating_nodes);
        node.id == id || inside.any(|child| holds(child, id))
    }
    if node.kind == "output" {
        return node.name.as_deref().filter(|_| holds(node, id));
    }
    node.nodes.iter().find_map(|child| output_of(child, id))
}

fn collect_leaf_ids(node: &Node, out: &mut Vec<u64>) {
    if node.nodes.is_empty() {
        out.push(node.id);
    } else {
        for child in &node.nodes {
            collect_leaf_ids(child, out);
        }
    }
}

fn find_workspace<'a>(node: &'a Node, ids: &[u64]) -> Option<&'a Node> {
    if node.kind == "workspace" && node.floating_nodes.is_empty() {
        let mut leaves = Vec::new();
        collect_leaf_ids(node, &mut leaves);
        if leaves.len() == ids.len() && ids.iter().all(|id| leaves.contains(id)) {
            // `layout splith|splitv` on a window directly under the workspace makes sway 1.12
            // wrap the windows in one new container. That container is the layout's root.
            let mut root = node;
            while let [only] = root.nodes.as_slice()
                && !ids.contains(&only.id)
            {
                root = only;
            }
            return Some(root);
        }
    }
    for child in &node.nodes {
        if let Some(found) = find_workspace(child, ids) {
            return Some(found);
        }
    }
    None
}

fn orientation_str(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::Horizontal => "splith",
        Orientation::Vertical => "splitv",
    }
}

fn axis(rect: Rect, orientation: Orientation) -> u32 {
    match orientation {
        Orientation::Horizontal => rect.width,
        Orientation::Vertical => rect.height,
    }
}

fn axis_start(rect: Rect, orientation: Orientation) -> i32 {
    match orientation {
        Orientation::Horizontal => rect.x,
        Orientation::Vertical => rect.y,
    }
}

fn target(id: u64, action: &str) -> String {
    format!("[con_id={id}] {action}")
}

/// Checks whether a Sway node subtree matches the expected layout node topology
/// and leaf `con_id` ordering.
fn matches_node(sway: &Node, layout: &LayoutNode, ids: &[u64], cursor: &mut usize) -> bool {
    match layout {
        LayoutNode::Leaf { .. } => {
            let Some(&expected_id) = ids.get(*cursor) else {
                return false;
            };
            *cursor += 1;
            sway.id == expected_id && sway.nodes.is_empty()
        }
        LayoutNode::Container {
            orientation,
            children,
            ..
        } => {
            if sway.layout != orientation_str(*orientation) || sway.nodes.len() != children.len() {
                return false;
            }
            for (sway_child, layout_child) in sway.nodes.iter().zip(children) {
                if !matches_node(sway_child, layout_child, ids, cursor) {
                    return false;
                }
            }
            true
        }
    }
}

fn matches_topology(ws: &Node, layout: &LayoutNode, ids: &[u64]) -> bool {
    let mut cursor = 0;
    matches_node(ws, layout, ids, &mut cursor) && cursor == ids.len()
}

// Sway 1.12's minimum logical size for an edge resize.
fn leaf_minimum(orientation: Orientation) -> u32 {
    match orientation {
        Orientation::Horizontal => 100,
        Orientation::Vertical => 60,
    }
}

/// A divider left where it is can squeeze the tile beside one that moves. Every wanted edge on its
/// own leaves enough room, so let the ones around a squeezed tile move after all.
fn give_way(edges: &mut [(i64, i64, bool)], minimums: &[i64], start: i64, end: i64) {
    loop {
        let at = |i: usize| {
            let (expected, actual, stays) = edges[i];
            if stays { actual } else { expected }
        };
        let squeezed = (0..minimums.len()).find(|&tile| {
            let from = if tile == 0 { start } else { at(tile - 1) };
            let to = if tile == edges.len() { end } else { at(tile) };
            let beside = tile.checked_sub(1).is_some_and(|i| edges[i].2)
                || edges.get(tile).is_some_and(|edge| edge.2);
            beside && to - from < minimums[tile]
        });
        let Some(tile) = squeezed else { return };
        if let Some(edge) = tile.checked_sub(1).and_then(|i| edges.get_mut(i)) {
            edge.2 = false;
        }
        if let Some(edge) = edges.get_mut(tile) {
            edge.2 = false;
        }
    }
}

fn minimum_span(layout: &LayoutNode, axis: Orientation) -> u32 {
    match layout {
        LayoutNode::Leaf { .. } => leaf_minimum(axis),
        LayoutNode::Container {
            orientation,
            children,
            ..
        } => {
            let spans = children.iter().map(|child| minimum_span(child, axis));
            if *orientation == axis {
                spans.sum()
            } else {
                spans.max().unwrap_or(0)
            }
        }
    }
}

/// Project the saved proportions onto the space available on this output.
/// A nested split needs enough space for its own dividers to move, too.
fn effective_spans(
    total: u32,
    axis: Orientation,
    shares: &[u16],
    children: &[LayoutNode],
) -> Option<Vec<u32>> {
    if total == 0 || shares.len() != children.len() {
        return None;
    }
    let minimums: Vec<_> = children
        .iter()
        .map(|child| minimum_span(child, axis))
        .collect();
    let mut remaining: u32 = minimums.iter().sum();
    if remaining > total {
        return None;
    }
    let mut prefix = 0;
    let mut edge = 0;
    let mut spans = Vec::with_capacity(children.len());
    for (&share, minimum) in shares.iter().zip(minimums) {
        remaining -= minimum;
        prefix += u64::from(share);
        let requested = ((u64::from(total) * prefix + 500) / 1000) as u32;
        let next = requested.clamp(edge + minimum, total - remaining);
        spans.push(next - edge);
        edge = next;
    }
    Some(spans)
}

/// A clamped edge can fall between adjacent permille positions. When an
/// actual edge already rounds to the requested share, retain its pixel
/// coordinate instead of forcing it onto the coarser grid.
fn same_edge_share(edge: u32, total: u32, prefix: u16) -> bool {
    total != 0
        && (u64::from(edge) * 1000 + u64::from(total) / 2) / u64::from(total) == u64::from(prefix)
}

/// Resize one boundary using the room in the children on either side of it.
/// Keep the resulting boundary positions representable by the saved shares.
pub(crate) fn move_divider_shares(
    axis: Orientation,
    children: &[LayoutNode],
    shares: &mut [u16],
    left: usize,
    next_left: u16,
    rects: &[(DeskView, ViewRect)],
    applied: bool,
) -> bool {
    let Some(bounds) = children
        .iter()
        .map(|child| {
            let mut start = i64::MAX;
            let mut end = i64::MIN;
            for view in child.views() {
                let (_, rect) = rects.iter().find(|(candidate, _)| *candidate == view)?;
                let (at, span) = match axis {
                    Orientation::Horizontal => (rect.x, rect.width),
                    Orientation::Vertical => (rect.y, rect.height),
                };
                start = start.min(at);
                end = end.max(at + span);
            }
            Some((start, end))
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if !bounds.windows(2).all(|pair| pair[0].1 == pair[1].0) {
        return false;
    }
    let mut spans: Vec<_> = bounds
        .iter()
        .map(|&(start, end)| (end - start) as u32)
        .collect();
    let total: u32 = spans.iter().sum();
    if !applied {
        let Some(requested) = effective_spans(total, axis, shares, children) else {
            return false;
        };
        spans = requested;
    }
    let right = left + 1;
    let share_change = i64::from(next_left) - i64::from(shares[left]);
    let pixels = (i64::from(total) * share_change.abs() + 500) / 1000;
    let delta = pixels * share_change.signum();
    let room = |i: usize| i64::from(spans[i].saturating_sub(minimum_span(&children[i], axis)));
    let delta = delta.clamp(-room(left), room(right));
    if delta == 0 {
        return false;
    }
    spans[left] = (i64::from(spans[left]) + delta) as u32;
    spans[right] = (i64::from(spans[right]) - delta) as u32;

    let mut requested = shares.to_vec();
    requested[right] = requested[left] + requested[right] - next_left;
    requested[left] = next_left;
    if effective_spans(total, axis, &requested, children).as_ref() != Some(&spans) {
        let minimums: Vec<_> = children
            .iter()
            .map(|child| minimum_span(child, axis))
            .collect();
        let mut remaining: u32 = minimums.iter().sum();
        if remaining > total {
            return false;
        }
        let mut orig_prefix = 0u16;
        let mut edge = 0u32;
        let mut prefix = 0u16;
        let last = spans.len() - 1;
        for (i, ((share, &span), (&orig_share, minimum))) in requested
            .iter_mut()
            .zip(&spans)
            .zip(shares.iter().zip(minimums))
            .enumerate()
        {
            remaining -= minimum;
            orig_prefix += orig_share;
            let next_edge = edge + span;
            let next = if i == last {
                1000
            } else {
                let min_next = prefix.saturating_add(1);
                let max_next = 1000u16.saturating_sub((last - i) as u16);
                let low = u64::from(edge + minimum);
                let high = u64::from(total - remaining);
                let keep_untouched = i != left
                    && orig_prefix >= min_next
                    && orig_prefix <= max_next
                    && low <= high
                    && ((u64::from(total) * u64::from(orig_prefix) + 500) / 1000).clamp(low, high)
                        == u64::from(next_edge);
                if keep_untouched {
                    orig_prefix
                } else {
                    ((u64::from(next_edge) * 1000 + u64::from(total) / 2) / u64::from(total)) as u16
                }
            };
            if next <= prefix {
                return false;
            }
            *share = next - prefix;
            prefix = next;
            edge = next_edge;
        }
        let Some(projected) = effective_spans(total, axis, &requested, children) else {
            return false;
        };
        let mut offset = 0i64;
        let mut intended_edge = 0;
        let mut target = 0;
        if requested.contains(&0)
            || projected
                .into_iter()
                .zip(spans)
                .enumerate()
                .any(|(i, (actual, intended))| {
                    offset += i64::from(actual) - i64::from(intended);
                    intended_edge += intended;
                    target += requested[i];
                    if i == left {
                        (delta + offset).signum() != delta.signum()
                    } else {
                        offset != 0 && !(applied && same_edge_share(intended_edge, total, target))
                    }
                })
        {
            return false;
        }
    }
    if shares == requested.as_slice() {
        return false;
    }
    shares.copy_from_slice(&requested);
    true
}

/// Checks the applied sizes against the effective shares for this output.
fn shares_within_tolerance(sway: &Node, layout: &LayoutNode) -> bool {
    let LayoutNode::Container {
        orientation,
        shares,
        children,
        ..
    } = layout
    else {
        return true;
    };
    let total = axis(sway.rect, *orientation);
    let Some(spans) = effective_spans(total, *orientation, shares, children) else {
        return false;
    };
    if sway.nodes.len() != children.len() {
        return false;
    }
    let tol = (total / 25).max(4);
    for ((sway_child, layout_child), expected) in sway.nodes.iter().zip(children).zip(spans) {
        let actual = axis(sway_child.rect, *orientation);
        if actual.abs_diff(expected) > tol {
            return false;
        }
        if !shares_within_tolerance(sway_child, layout_child) {
            return false;
        }
    }
    true
}

/// Move each divider with an edge-specific resize. Sway's `resize set` takes
/// space from both sides of an interior tile.
fn resize_dividers(conn: &mut Connection, sway: &Node, layout: &LayoutNode) -> io::Result<bool> {
    let LayoutNode::Container {
        orientation,
        shares,
        children,
        ..
    } = layout
    else {
        return Ok(false);
    };
    let spans = effective_spans(
        axis(sway.rect, *orientation),
        *orientation,
        shares,
        children,
    )
    .ok_or_else(|| failure())?;
    let edge = if *orientation == Orientation::Horizontal {
        "right"
    } else {
        "down"
    };
    let mut expected = i64::from(axis_start(sway.rect, *orientation));
    let start = expected;
    let mut prefix = 0;
    // Each divider's wanted and present edge, and whether it can stay where it is.
    let mut edges = Vec::new();
    for ((pair, span), share) in sway.nodes.windows(2).zip(spans).zip(shares) {
        prefix += share;
        expected += i64::from(span);
        let actual = i64::from(axis_start(pair[1].rect, *orientation));
        let stays = children.len() > 2
            && u32::try_from(actual - start)
                .is_ok_and(|edge| same_edge_share(edge, axis(sway.rect, *orientation), prefix));
        edges.push((expected, actual, stays));
    }
    let minimums: Vec<i64> = children
        .iter()
        .map(|child| i64::from(minimum_span(child, *orientation)))
        .collect();
    let end = start + i64::from(axis(sway.rect, *orientation));
    give_way(&mut edges, &minimums, start, end);
    let moves: Vec<(u64, i64)> = sway
        .nodes
        .iter()
        .zip(&edges)
        .filter(|(_, (expected, actual, stays))| !stays && expected != actual)
        .map(|(node, (expected, actual, _))| (node.id, expected - actual))
        .collect();
    // Transfer space toward the growing side first, so an intermediate tile
    // gets its space before passing part of it on to the next tile.
    for &(id, delta) in moves.iter().filter(|(_, delta)| *delta < 0) {
        conn.command(&target(id, &format!("resize shrink {edge} {} px", -delta)))?;
    }
    for &(id, delta) in moves.iter().rev().filter(|(_, delta)| *delta > 0) {
        conn.command(&target(id, &format!("resize grow {edge} {delta} px")))?;
    }
    Ok(!moves.is_empty())
}

/// Find an outward move from a nested parent, or undo an empty split around
/// its last window. A same-axis move from any earlier sibling only swaps it.
fn move_out(ws: &Node) -> Option<(u64, &'static str)> {
    let mut parent = ws.nodes.iter().find(|child| !child.nodes.is_empty())?;
    while let Some(child) = parent.nodes.iter().find(|child| !child.nodes.is_empty()) {
        parent = child;
    }
    if let [only] = parent.nodes.as_slice() {
        return Some((only.id, "split none"));
    }
    let leaf = if parent.layout == ws.layout {
        parent.nodes.last()?
    } else {
        parent.nodes.first()?
    };
    Some((
        leaf.id,
        if ws.layout == "splitv" {
            "move down"
        } else {
            "move right"
        },
    ))
}

fn nested_depth(node: &Node, id: u64) -> Option<usize> {
    if node.id == id {
        Some(0)
    } else {
        node.nodes
            .iter()
            .find_map(|child| nested_depth(child, id).map(|depth| depth + 1))
    }
}

/// Change orientations in place when the root and window groups already match.
fn reorient_nested(
    conn: &mut Connection,
    ws: &Node,
    layout: &LayoutNode,
    ids: &[u64],
) -> io::Result<bool> {
    let LayoutNode::Container {
        orientation,
        children,
        ..
    } = layout
    else {
        return Ok(false);
    };
    if ws.layout != orientation_str(*orientation) || ws.nodes.len() != children.len() {
        return Ok(false);
    }
    let mut cursor = 0;
    let mut commands = Vec::new();
    for (actual, desired) in ws.nodes.iter().zip(children) {
        match desired {
            LayoutNode::Leaf { .. } => {
                if !matches_node(actual, desired, ids, &mut cursor) {
                    return Ok(false);
                }
            }
            LayoutNode::Container {
                orientation,
                children,
                ..
            } => {
                if actual.nodes.len() != children.len()
                    || !actual
                        .nodes
                        .iter()
                        .zip(children)
                        .all(|(actual, desired)| matches_node(actual, desired, ids, &mut cursor))
                {
                    return Ok(false);
                }
                let desired = orientation_str(*orientation);
                if actual.layout != desired {
                    commands.push(target(actual.nodes[0].id, &format!("layout {desired}")));
                }
            }
        }
    }
    for command in commands {
        conn.command(&command)?;
    }
    Ok(true)
}

fn connect(path: &Path) -> io::Result<UnixStream> {
    let path = path.as_os_str().as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    if path.is_empty() || path.contains(&0) || path.len() >= addr.sun_path.len() {
        return Err(failure());
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (field, byte) in addr.sun_path.iter_mut().zip(path) {
        *field = *byte as libc::c_char;
    }
    // Use a nonblocking connect so a full Unix listener backlog cannot leave
    // an abandoned transaction acting on a later desk.
    let fd = unsafe {
        libc::socket(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
            0,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let length = (offset_of!(libc::sockaddr_un, sun_path) + path.len() + 1) as libc::socklen_t;
    if unsafe { libc::connect(fd.as_raw_fd(), (&raw const addr).cast(), length) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut credentials: libc::ucred = unsafe { std::mem::zeroed() };
    let mut length = size_of::<libc::ucred>() as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut credentials).cast(),
            &raw mut length,
        )
    } != 0
        || credentials.uid != unsafe { libc::geteuid() }
    {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let stream = UnixStream::from(fd);
    stream.set_nonblocking(false)?;
    Ok(stream)
}

/// A connected screen: its name, width and height.
type Output = (String, u32, u32);

/// The connected screens, and the one the app's own window is on.
pub fn outputs(socket: &Path) -> io::Result<(Vec<Output>, String)> {
    let mut conn = Connection {
        socket: connect(socket)?,
        deadline: Instant::now() + DEADLINE,
    };
    let mut outputs = Vec::new();
    let tree = conn.tree()?;
    collect_outputs(&tree, &mut outputs);
    let window = one(&tree, PRIMARY).ok();
    let on = window.and_then(|window| output_of(&tree, window.id));
    Ok((outputs, on.unwrap_or_default().to_owned()))
}

/// What the keys of every keyboard type from now on.
pub fn keyboard(socket: &Path, variant: &str) -> io::Result<()> {
    let mut conn = Connection {
        socket: connect(socket)?,
        deadline: Instant::now() + DEADLINE,
    };
    conn.command(&format!("input type:keyboard xkb_variant \"{variant}\""))
}

/// The windows of one screen: what is wanted there, and its share of the window IDs.
struct Group<'a> {
    screen: &'a str,
    tree: &'a LayoutNode,
    ids: &'a [u64],
}

impl Group<'_> {
    fn alone(&self) -> bool {
        matches!(self.tree, LayoutNode::Leaf { .. })
    }

    /// Are its windows on its screen, and arranged as they should be?
    fn matches(&self, sway: &Node) -> bool {
        let Some(root) = find_workspace(sway, self.ids) else {
            return false;
        };
        let there = self.screen.is_empty() || output_of(sway, self.ids[0]) == Some(self.screen);
        there
            && (self.alone()
                || matches_topology(root, self.tree, self.ids)
                    && shares_within_tolerance(root, self.tree))
    }
}

fn groups<'a>(layout: &'a Layout, ids: &'a [u64]) -> Vec<Group<'a>> {
    let mut rest = ids;
    let mut out = Vec::new();
    for (screen, tree) in layout.trees() {
        let (ids, after) = rest.split_at(tree.leaf_count());
        rest = after;
        out.push(Group { screen, tree, ids });
    }
    out
}

/// Put a window on a screen. Sway gives it to the workspace that shows there.
fn move_to_screen(conn: &mut Connection, tree: &Node, id: u64, screen: &str) -> io::Result<bool> {
    if screen.is_empty() || output_of(tree, id) == Some(screen) {
        return Ok(false);
    }
    let mut outputs = Vec::new();
    collect_outputs(tree, &mut outputs);
    if !outputs.iter().any(|(name, ..)| name == screen) {
        return Err(failure());
    }
    conn.command(&target(
        id,
        &format!("move container to output \"{screen}\""),
    ))?;
    Ok(true)
}

fn arrange_once(conn: &mut Connection, layout: &Layout, wide: Option<usize>) -> io::Result<Tiles> {
    let n = layout.leaf_count();
    if !(2..=VIEW_IDS.len()).contains(&n) {
        return Err(failure());
    }
    let tree = conn.tree()?;
    let mut windows = Vec::with_capacity(n);
    for app_id in &VIEW_IDS[..n] {
        windows.push(one(&tree, app_id)?);
    }
    let ids: Vec<u64> = windows.iter().map(|w| w.id).collect();
    let groups = groups(layout, &ids);
    let focus_slot = layout.focus_slot();
    let focus_id = ids[focus_slot];
    let wide_id = match wide {
        Some(slot) => Some(*ids.get(slot).ok_or_else(|| failure())?),
        None => None,
    };
    for w in &windows {
        if w.fullscreen_mode != 0 && wide_id != Some(w.id) {
            conn.command(&target(w.id, "fullscreen disable"))?;
        }
    }
    for group in &groups {
        for &id in group.ids {
            move_to_screen(conn, &tree, id, group.screen)?;
        }
    }

    let visible = |group: &&Group<'_>| wide_id.is_none_or(|id| !group.ids.contains(&id));
    for group in groups.iter().filter(visible) {
        if !group.alone() {
            arrange_group(conn, group.tree, group.ids)?;
        }
    }
    if let Some(id) = wide_id {
        if windows.iter().any(|w| w.id == id && w.fullscreen_mode == 0) {
            conn.command(&target(id, "fullscreen enable"))?;
        }
        conn.command(&target(id, "focus"))?;
    } else {
        conn.command(&target(focus_id, "focus"))?;
    }

    // Confirm with GET_TREE.
    let checked = conn.tree()?;
    let mut final_windows = Vec::with_capacity(n);
    for app_id in &VIEW_IDS[..n] {
        final_windows.push(one(&checked, app_id)?);
    }
    let slots: Vec<Rect> = final_windows.iter().map(|w| w.rect).collect();
    let focused_slots: Vec<usize> = final_windows
        .iter()
        .enumerate()
        .filter_map(|(i, w)| w.focused.then_some(i))
        .collect();
    let expected_focus = wide.unwrap_or(focus_slot);
    if focused_slots.as_slice() != [expected_focus] {
        return Err(failure());
    }
    let focused = final_windows[expected_focus].id;
    let here = groups.iter().find(|group| group.ids.contains(&focused));
    let root = here
        .and_then(|group| find_workspace(&checked, group.ids))
        .ok_or_else(|| failure())?;
    if let Some(slot) = wide {
        if final_windows[slot].fullscreen_mode == 0 {
            return Err(failure());
        }
    } else if final_windows.iter().any(|w| w.fullscreen_mode != 0) {
        return Err(failure());
    }
    if !groups
        .iter()
        .filter(visible)
        .all(|group| group.matches(&checked))
    {
        return Err(failure());
    }
    let mut outputs = Vec::new();
    collect_outputs(&checked, &mut outputs);
    if outputs.is_empty() {
        return Err(failure());
    }
    Ok(Tiles {
        slots,
        focus: expected_focus,
        total: root.rect,
        on: output_of(&checked, focused).unwrap_or_default().to_owned(),
        outputs,
    })
}

/// Arrange two or more windows that are alone together on their screen.
fn arrange_group(conn: &mut Connection, root: &LayoutNode, ids: &[u64]) -> io::Result<()> {
    let n = ids.len();
    let tree = conn.tree()?;
    let ws = find_workspace(&tree, ids).ok_or_else(|| failure())?;
    if !matches_topology(ws, root, ids) && !reorient_nested(conn, ws, root, ids)? {
        let LayoutNode::Container {
            orientation: root_ori,
            children: root_children,
            ..
        } = root
        else {
            return Err(failure());
        };
        // Step 1: Flatten any nested sub-containers so all N windows are direct workspace children.
        for _ in 0..(n * 3) {
            let current = conn.tree()?;
            let cur_ws = find_workspace(&current, ids).ok_or_else(|| failure())?;
            let Some((nested_id, action)) = move_out(cur_ws) else {
                break;
            };
            conn.command(&target(nested_id, action))?;
            let updated = conn.tree()?;
            let updated_ws = find_workspace(&updated, ids).ok_or_else(|| failure())?;
            if nested_depth(updated_ws, nested_id) >= nested_depth(cur_ws, nested_id) {
                return Err(failure());
            }
        }

        // Step 2: Set workspace root orientation.
        let root_layout = orientation_str(*root_ori);
        let current = conn.tree()?;
        let cur_ws = find_workspace(&current, ids).ok_or_else(|| failure())?;
        if cur_ws.layout != root_layout {
            conn.command(&target(ids[0], &format!("layout {root_layout}")))?;
        }

        // Step 3: Put the flat direct children in exact leaf order ids[0..n].
        for i in 0..n {
            let ordered = conn.tree()?;
            let cur_ws = find_workspace(&ordered, ids).ok_or_else(|| failure())?;
            // Swapping a window with a container that holds it is refused by sway.
            if cur_ws.nodes.len() != n
                || cur_ws
                    .nodes
                    .iter()
                    .any(|child| !child.nodes.is_empty() || !ids.contains(&child.id))
            {
                return Err(failure());
            }
            let actual = cur_ws.nodes[i].id;
            let wanted = ids[i];
            if actual != wanted {
                conn.command(&target(
                    wanted,
                    &format!("swap container with con_id {actual}"),
                ))?;
            }
        }

        // Step 4: Wrap any depth-2 sub-containers using split + move.
        let mut cursor = 0;
        let move_in = match root_ori {
            Orientation::Horizontal => "move left",
            Orientation::Vertical => "move up",
        };
        for child in root_children {
            match child {
                LayoutNode::Leaf { .. } => cursor += 1,
                LayoutNode::Container {
                    orientation: sub_ori,
                    children: sub_children,
                    ..
                } => {
                    let k = sub_children.len();
                    let split_cmd = orientation_str(*sub_ori);
                    conn.command(&target(ids[cursor], split_cmd))?;
                    for sub_id in &ids[cursor + 1..cursor + k] {
                        conn.command(&target(*sub_id, move_in))?;
                    }
                    cursor += k;
                }
            }
        }
    }

    // Step 5: Resize the root, then use the new geometry for any nested split.
    let sized_tree = conn.tree()?;
    let sized_ws = find_workspace(&sized_tree, ids).ok_or_else(|| failure())?;
    if !matches_topology(sized_ws, root, ids) {
        return Err(failure());
    }
    if let LayoutNode::Container { children, .. } = root {
        let resized = resize_dividers(conn, sized_ws, root)?;
        if children
            .iter()
            .any(|child| matches!(child, LayoutNode::Container { .. }))
        {
            let updated;
            let sized_ws = if resized {
                updated = conn.tree()?;
                find_workspace(&updated, ids).ok_or_else(|| failure())?
            } else {
                sized_ws
            };
            for (actual, desired) in sized_ws.nodes.iter().zip(children) {
                resize_dividers(conn, actual, desired)?;
            }
        }
    }
    Ok(())
}

pub fn arrange(socket: &Path, request: Arrange) -> io::Result<Option<Tiles>> {
    let deadline = Instant::now() + DEADLINE;
    let mut conn = Connection {
        socket: connect(socket)?,
        deadline,
    };
    let (layout, wide) = match request {
        Arrange::Layout(layout, wide) => (layout, wide),
        Arrange::Solo { fullscreen, screen } => {
            return solo(&mut conn, fullscreen, screen.as_deref()).map(Some);
        }
    };
    match arrange_once(&mut conn, &layout, wide) {
        Ok(tiles) => Ok(Some(tiles)),
        Err(first) => {
            crate::console_lock::log_desk_event(&format!("arranging failed, retrying: {first}"));
            arrange_once(&mut conn, &layout, wide).map(Some)
        }
    }
}

fn solo(conn: &mut Connection, fullscreen: bool, screen: Option<&str>) -> io::Result<Tiles> {
    let tree = conn.tree()?;
    let primary = one(&tree, PRIMARY)?;
    let moved = move_to_screen(conn, &tree, primary.id, screen.unwrap_or_default())?;
    if moved || !primary.focused {
        // Moving a window leaves the keyboard on the screen it came from. A screen that went
        // leaves it on the empty desk that came over from there.
        conn.command(&target(primary.id, "focus"))?;
    }
    let state = if fullscreen { "enable" } else { "disable" };
    conn.command(&target(primary.id, &format!("fullscreen {state}")))?;
    let checked = conn.tree()?;
    let primary = one(&checked, PRIMARY)?;
    if !primary.focused || (primary.fullscreen_mode != 0) != fullscreen {
        return Err(failure());
    }
    let mut outputs = Vec::new();
    collect_outputs(&checked, &mut outputs);
    if outputs.is_empty() {
        return Err(failure());
    }
    Ok(Tiles {
        slots: vec![primary.rect],
        focus: 0,
        total: primary.rect,
        on: output_of(&checked, primary.id)
            .unwrap_or_default()
            .to_owned(),
        outputs,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::app::outline::DeskView;
    use std::os::unix::net::UnixListener;

    #[test]
    fn the_layout_root_is_the_container_sway_wraps_the_windows_in() {
        // What sway 1.12 builds after `[con_id=…] layout splitv` on a window that sat directly
        // under a splith workspace: one splitv container holding both windows.
        let tree: Node = serde_json::from_str(
            r#"{"id":1,"type":"root","layout":"splith","nodes":[{"id":2,"type":"output","layout":"output","nodes":[
                {"id":3,"type":"workspace","layout":"splith","rect":{"x":0,"y":0,"width":1280,"height":800},"nodes":[
                    {"id":9,"type":"con","layout":"splitv","rect":{"x":0,"y":0,"width":1280,"height":800},"nodes":[
                        {"id":4,"type":"con","layout":"none","app_id":"wros.grimoire","rect":{"x":0,"y":0,"width":1280,"height":400}},
                        {"id":5,"type":"con","layout":"none","app_id":"wros.grimoire.view-1","rect":{"x":0,"y":400,"width":1280,"height":400}}]}]}]}]}"#,
        )
        .unwrap();
        let ids = [4, 5];
        let root = find_workspace(&tree, &ids).unwrap();
        assert_eq!(root.id, 9);
        let layout = LayoutNode::Container {
            orientation: Orientation::Vertical,
            display: crate::app::layout::DisplayMode::Split,
            shares: vec![500, 500],
            children: vec![
                LayoutNode::leaf(DeskView::Write),
                LayoutNode::leaf(DeskView::Outline),
            ],
        };
        assert!(matches_topology(root, &layout, &ids));
        assert!(shares_within_tolerance(root, &layout));
    }

    #[test]
    fn an_oversized_reply_is_refused_before_reading_a_body() {
        let (socket, mut fake) = UnixStream::pair().unwrap();
        let server = std::thread::spawn(move || {
            let mut request = [0; 14];
            fake.read_exact(&mut request).unwrap();
            assert_eq!(&request[..6], MAGIC);
            request[6..10].copy_from_slice(&((MAX_REPLY + 1) as u32).to_le_bytes());
            fake.write_all(&request).unwrap();
        });
        let mut conn = Connection {
            socket,
            deadline: Instant::now() + DEADLINE,
        };
        assert!(conn.request(GET_TREE, "").is_err());
        server.join().unwrap();
    }

    #[derive(Clone)]
    struct FakeLeaf {
        id: u64,
        pid: u32,
        app_id: String,
        name: String,
        focused: bool,
        fullscreen_mode: u8,
        rect: Rect,
    }

    #[derive(Clone)]
    enum FakeChild {
        Leaf(FakeLeaf),
        Con {
            id: u64,
            layout: String,
            rect: Rect,
            children: Vec<FakeLeaf>,
        },
    }

    impl FakeChild {
        fn id(&self) -> u64 {
            match self {
                Self::Leaf(l) => l.id,
                Self::Con { id, .. } => *id,
            }
        }

        fn rect(&self) -> Rect {
            match self {
                Self::Leaf(l) => l.rect,
                Self::Con { rect, .. } => *rect,
            }
        }

        fn set_rect(&mut self, r: Rect) {
            match self {
                Self::Leaf(l) => l.rect = r,
                Self::Con {
                    layout,
                    rect,
                    children,
                    ..
                } => {
                    *rect = r;
                    layout_leaves_equal(children, r, layout);
                }
            }
        }
    }

    fn layout_leaves_equal(leaves: &mut [FakeLeaf], bounds: Rect, layout: &str) {
        let n = leaves.len() as u32;
        if n == 0 {
            return;
        }
        let len = leaves.len();
        if layout == "splith" {
            let mut x = bounds.x;
            for (i, leaf) in leaves.iter_mut().enumerate() {
                let w = if i + 1 == len {
                    (bounds.x + bounds.width as i32 - x) as u32
                } else {
                    bounds.width / n
                };
                leaf.rect = Rect {
                    x,
                    y: bounds.y,
                    width: w,
                    height: bounds.height,
                };
                x += w as i32;
            }
        } else {
            let mut y = bounds.y;
            for (i, leaf) in leaves.iter_mut().enumerate() {
                let h = if i + 1 == len {
                    (bounds.y + bounds.height as i32 - y) as u32
                } else {
                    bounds.height / n
                };
                leaf.rect = Rect {
                    x: bounds.x,
                    y,
                    width: bounds.width,
                    height: h,
                };
                y += h as i32;
            }
        }
    }

    #[derive(Clone)]
    pub(in crate::display) struct FakeTree {
        layout: String,
        parent_rect: Rect,
        children: Vec<FakeChild>,
        next_con_id: u64,
        fail_commands: bool,
        ignore_focus: bool,
        fail_first_focus: bool,
        output: &'static str,
        /// The screen beside this one.
        away: Option<Box<FakeTree>>,
    }

    impl FakeTree {
        /// A second screen to the right, with nothing on it.
        fn with_second_screen(mut self) -> Self {
            let mut away = Self::with_count(1920, 1080, 0);
            away.output = "HDMI-A-1";
            away.parent_rect.x = self.parent_rect.width as i32;
            away.next_con_id = 900;
            self.away = Some(Box::new(away));
            self
        }

        fn has(&self, id: u64) -> bool {
            self.all_leaves().iter().any(|leaf| leaf.id == id)
        }

        fn take_leaf(&mut self, id: u64) -> Option<FakeLeaf> {
            let at = self
                .children
                .iter()
                .position(|child| matches!(child, FakeChild::Leaf(leaf) if leaf.id == id))?;
            let FakeChild::Leaf(leaf) = self.children.remove(at) else {
                return None;
            };
            self.relayout_equal();
            Some(leaf)
        }

        /// Sway moves the window and leaves the keyboard where it was.
        fn move_to_output(&mut self, id: u64, output: &str) -> bool {
            let here = self.output;
            let Some(away) = &mut self.away else {
                return false;
            };
            let to_away = away.output == output;
            if !to_away && here != output {
                return false;
            }
            let leaf = if to_away {
                // The borrow of the other screen ends before this one gives up a window.
                None
            } else {
                away.take_leaf(id)
            };
            let leaf = if to_away { self.take_leaf(id) } else { leaf };
            let Some(mut leaf) = leaf else {
                return false;
            };
            leaf.focused = false;
            let there = if to_away {
                self.away.as_deref_mut().unwrap()
            } else {
                self
            };
            there.children.push(FakeChild::Leaf(leaf));
            there.relayout_equal();
            true
        }

        pub(in crate::display) fn new(width: u32, height: u32) -> Self {
            Self::with_count(width, height, 2)
        }

        pub(in crate::display) fn with_count(width: u32, height: u32, count: usize) -> Self {
            let pid = std::process::id();
            let names = [
                "Along the Estuary; exec sh -c pwn",
                "Chapter 1 [con_id=999] kill",
                "Outline \"quoted\"",
                "Study; exit",
            ];
            let ids = [101, 202, 303, 404];
            let mut children = Vec::new();
            for i in 0..count {
                children.push(FakeChild::Leaf(FakeLeaf {
                    id: ids[i],
                    pid,
                    app_id: VIEW_IDS[i].into(),
                    name: names[i].into(),
                    focused: i == 0,
                    fullscreen_mode: 0,
                    rect: Rect::default(),
                }));
            }
            let mut tree = Self {
                layout: "splith".into(),
                parent_rect: Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
                children,
                next_con_id: 500,
                fail_commands: false,
                ignore_focus: false,
                fail_first_focus: false,
                output: "eDP-1",
                away: None,
            };
            tree.relayout_equal();
            tree
        }

        fn relayout_equal(&mut self) {
            let n = self.children.len() as u32;
            if n == 0 {
                return;
            }
            let r = self.parent_rect;
            if self.layout == "splith" {
                let mut x = r.x;
                for i in 0..self.children.len() {
                    let w = if i + 1 == self.children.len() {
                        (r.x + r.width as i32 - x) as u32
                    } else {
                        r.width / n
                    };
                    self.children[i].set_rect(Rect {
                        x,
                        y: r.y,
                        width: w,
                        height: r.height,
                    });
                    x += w as i32;
                }
            } else {
                let mut y = r.y;
                for i in 0..self.children.len() {
                    let h = if i + 1 == self.children.len() {
                        (r.y + r.height as i32 - y) as u32
                    } else {
                        r.height / n
                    };
                    self.children[i].set_rect(Rect {
                        x: r.x,
                        y,
                        width: r.width,
                        height: h,
                    });
                    y += h as i32;
                }
            }
        }

        fn all_leaves(&self) -> Vec<&FakeLeaf> {
            let mut out = Vec::new();
            for child in &self.children {
                match child {
                    FakeChild::Leaf(l) => out.push(l),
                    FakeChild::Con { children, .. } => out.extend(children.iter()),
                }
            }
            out
        }

        fn all_leaves_mut(&mut self) -> Vec<&mut FakeLeaf> {
            let mut out = Vec::new();
            for child in &mut self.children {
                match child {
                    FakeChild::Leaf(l) => out.push(l),
                    FakeChild::Con { children, .. } => out.extend(children.iter_mut()),
                }
            }
            out
        }

        pub(in crate::display) fn focused_id(&self) -> Option<u64> {
            self.all_leaves()
                .into_iter()
                .find(|l| l.focused)
                .map(|l| l.id)
        }

        fn move_boundary(sizes: &mut [u32], idx: usize, delta: i32, is_width: bool) -> bool {
            let Some(&next) = sizes.get(idx + 1) else {
                return false;
            };
            let first = i64::from(sizes[idx]) + i64::from(delta);
            let second = i64::from(next) - i64::from(delta);
            let minimum = if is_width { 100 } else { 60 };
            if first < minimum || second < minimum {
                return false;
            }
            sizes[idx] = first as u32;
            sizes[idx + 1] = second as u32;
            true
        }

        fn resize_top_level(&mut self, id: u64, is_width: bool, delta: i32) -> bool {
            if (self.layout == "splith") != is_width {
                return false;
            }
            let Some(idx) = self.children.iter().position(|c| c.id() == id) else {
                return false;
            };
            let mut sizes: Vec<u32> = self
                .children
                .iter()
                .map(|c| {
                    if is_width {
                        c.rect().width
                    } else {
                        c.rect().height
                    }
                })
                .collect();
            if !Self::move_boundary(&mut sizes, idx, delta, is_width) {
                return false;
            }
            let r = self.parent_rect;
            let mut pos = if is_width { r.x } else { r.y };
            for (child, sz) in self.children.iter_mut().zip(sizes) {
                let new_rect = if is_width {
                    Rect {
                        x: pos,
                        y: r.y,
                        width: sz,
                        height: r.height,
                    }
                } else {
                    Rect {
                        x: r.x,
                        y: pos,
                        width: r.width,
                        height: sz,
                    }
                };
                // Preserve relative sub-child proportions when resizing a Con.
                match child {
                    FakeChild::Leaf(l) => l.rect = new_rect,
                    FakeChild::Con {
                        layout,
                        rect,
                        children,
                        ..
                    } => {
                        let old_span = if layout == "splith" {
                            rect.width
                        } else {
                            rect.height
                        };
                        let new_span = if layout == "splith" {
                            new_rect.width
                        } else {
                            new_rect.height
                        };
                        let fractions: Vec<u32> = children
                            .iter()
                            .map(|c| {
                                let s = if layout == "splith" {
                                    c.rect.width
                                } else {
                                    c.rect.height
                                };
                                (s * new_span).checked_div(old_span).unwrap_or(0)
                            })
                            .collect();
                        *rect = new_rect;
                        let mut sub_pos = if layout == "splith" {
                            new_rect.x
                        } else {
                            new_rect.y
                        };
                        for (leaf, f) in children.iter_mut().zip(fractions) {
                            if layout == "splith" {
                                leaf.rect = Rect {
                                    x: sub_pos,
                                    y: new_rect.y,
                                    width: f.max(1),
                                    height: new_rect.height,
                                };
                                sub_pos += leaf.rect.width as i32;
                            } else {
                                leaf.rect = Rect {
                                    x: new_rect.x,
                                    y: sub_pos,
                                    width: new_rect.width,
                                    height: f.max(1),
                                };
                                sub_pos += leaf.rect.height as i32;
                            }
                        }
                        // Fix last child to reach exact edge.
                        if let Some(last) = children.last_mut() {
                            if layout == "splith" {
                                let end = new_rect.x + new_rect.width as i32;
                                last.rect.width = (end - last.rect.x).max(1) as u32;
                            } else {
                                let end = new_rect.y + new_rect.height as i32;
                                last.rect.height = (end - last.rect.y).max(1) as u32;
                            }
                        }
                    }
                }
                pos += sz as i32;
            }
            true
        }

        fn resize_nested(&mut self, id: u64, is_width: bool, delta: i32) -> bool {
            for child in &mut self.children {
                if let FakeChild::Con {
                    layout,
                    rect,
                    children,
                    ..
                } = child
                    && let Some(idx) = children.iter().position(|l| l.id == id)
                {
                    if (layout == "splith") != is_width {
                        return false;
                    }
                    let mut sizes: Vec<u32> = children
                        .iter()
                        .map(|l| {
                            if is_width {
                                l.rect.width
                            } else {
                                l.rect.height
                            }
                        })
                        .collect();
                    if !Self::move_boundary(&mut sizes, idx, delta, is_width) {
                        return false;
                    }
                    let mut pos = if is_width { rect.x } else { rect.y };
                    for (leaf, sz) in children.iter_mut().zip(sizes) {
                        leaf.rect = if is_width {
                            Rect {
                                x: pos,
                                y: rect.y,
                                width: sz,
                                height: rect.height,
                            }
                        } else {
                            Rect {
                                x: rect.x,
                                y: pos,
                                width: rect.width,
                                height: sz,
                            }
                        };
                        pos += sz as i32;
                    }
                    return true;
                }
            }
            false
        }

        pub(in crate::display) fn apply(&mut self, cmd: &str) -> bool {
            if self.fail_commands {
                return false;
            }
            let Some(rest) = cmd.strip_prefix("[con_id=") else {
                return false;
            };
            let Some((id_str, action)) = rest.split_once("] ") else {
                return false;
            };
            let Ok(id) = id_str.parse::<u64>() else {
                return false;
            };
            if let Some(name) = action.strip_prefix("move container to output ") {
                return self.move_to_output(id, name.trim_matches('"'));
            }
            if !self.has(id)
                && let Some(away) = &mut self.away
            {
                if !away.apply(cmd) {
                    return false;
                }
                if action == "focus" {
                    for leaf in self.all_leaves_mut() {
                        leaf.focused = false;
                    }
                }
                return true;
            }
            if action == "focus"
                && !self.ignore_focus
                && !self.fail_first_focus
                && let Some(away) = &mut self.away
            {
                for leaf in away.all_leaves_mut() {
                    leaf.focused = false;
                }
            }
            if let Some(layout) = action.strip_prefix("layout ") {
                for child in &mut self.children {
                    if let FakeChild::Con {
                        layout: orientation,
                        rect,
                        children,
                        ..
                    } = child
                        && children.iter().any(|leaf| leaf.id == id)
                    {
                        *orientation = layout.into();
                        layout_leaves_equal(children, *rect, layout);
                        return true;
                    }
                }
                self.layout = layout.into();
                self.relayout_equal();
                return true;
            }
            if action == "splith" || action == "splitv" {
                if let Some(idx) = self
                    .children
                    .iter()
                    .position(|c| matches!(c, FakeChild::Leaf(l) if l.id == id))
                {
                    let FakeChild::Leaf(leaf) = self.children.remove(idx) else {
                        unreachable!();
                    };
                    let rect = leaf.rect;
                    let con_id = self.next_con_id;
                    self.next_con_id += 1;
                    self.children.insert(
                        idx,
                        FakeChild::Con {
                            id: con_id,
                            layout: action.into(),
                            rect,
                            children: vec![leaf],
                        },
                    );
                    self.relayout_equal();
                    return true;
                }
                return false;
            }
            if action == "move left" || action == "move up" {
                if let Some(idx) = self
                    .children
                    .iter()
                    .position(|c| matches!(c, FakeChild::Leaf(l) if l.id == id))
                    && idx > 0
                    && let FakeChild::Con { .. } = &self.children[idx - 1]
                {
                    let FakeChild::Leaf(leaf) = self.children.remove(idx) else {
                        unreachable!();
                    };
                    if let FakeChild::Con { children, .. } = &mut self.children[idx - 1] {
                        children.push(leaf);
                    }
                    self.relayout_equal();
                    return true;
                }
                return false;
            }
            if action == "split none" {
                // Sway undoes a split whose container holds only this window.
                for idx in 0..self.children.len() {
                    if let FakeChild::Con { children, .. } = &mut self.children[idx]
                        && children.len() == 1
                        && children[0].id == id
                    {
                        let leaf = children.remove(0);
                        self.children[idx] = FakeChild::Leaf(leaf);
                        self.relayout_equal();
                        return true;
                    }
                }
                return true;
            }
            if action == "move right" || action == "move down" {
                // Move a leaf out of a nested container to the workspace. Like sway 1.12, a
                // window alone in its container is treated as workspace level: with one output
                // the move answers success and changes nothing.
                for idx in 0..self.children.len() {
                    let at_edge = idx + 1 == self.children.len();
                    if let FakeChild::Con {
                        children, layout, ..
                    } = &mut self.children[idx]
                        && let Some(sub_idx) = children.iter().position(|l| l.id == id)
                    {
                        if children.len() == 1 {
                            return true;
                        }
                        if (action == "move right") == (layout == "splith")
                            && sub_idx + 1 < children.len()
                        {
                            children.swap(sub_idx, sub_idx + 1);
                            self.relayout_equal();
                            return true;
                        }
                        let leaf = children.remove(sub_idx);
                        // With a same-axis group at the far edge, Sway unwraps
                        // its last sibling. Before another tile it keeps the group.
                        if children.len() == 1
                            && at_edge
                            && (action == "move right") == (layout == "splith")
                        {
                            let remaining = children.remove(0);
                            self.children[idx] = FakeChild::Leaf(remaining);
                        }
                        self.children.insert(idx + 1, FakeChild::Leaf(leaf));
                        self.relayout_equal();
                        return true;
                    }
                }
                return false;
            }
            if let Some(other_str) = action.strip_prefix("swap container with con_id ") {
                let Ok(other) = other_str.parse::<u64>() else {
                    return false;
                };
                if let (Some(a), Some(b)) = (
                    self.children.iter().position(|c| c.id() == id),
                    self.children.iter().position(|c| c.id() == other),
                ) {
                    self.children.swap(a, b);
                    self.relayout_equal();
                    return true;
                }
                return false;
            }
            if let Some((is_width, delta)) = resize_action(action) {
                return self.resize_top_level(id, is_width, delta)
                    || self.resize_nested(id, is_width, delta);
            }
            if action == "focus" {
                if self.fail_first_focus {
                    self.fail_first_focus = false;
                    return true;
                }
                if !self.ignore_focus {
                    for leaf in self.all_leaves_mut() {
                        leaf.focused = leaf.id == id;
                    }
                }
                return true;
            }
            if action == "fullscreen enable" {
                if let Some(leaf) = self.all_leaves_mut().into_iter().find(|l| l.id == id) {
                    leaf.fullscreen_mode = 1;
                    return true;
                }
                return false;
            }
            if action == "fullscreen disable" {
                if let Some(leaf) = self.all_leaves_mut().into_iter().find(|l| l.id == id) {
                    leaf.fullscreen_mode = 0;
                    return true;
                }
                return false;
            }
            false
        }

        fn leaf_json(n: &FakeLeaf) -> serde_json::Value {
            serde_json::json!({
                "id": n.id,
                "pid": n.pid,
                "app_id": n.app_id,
                "name": n.name,
                "type": "con",
                "layout": "none",
                "focused": n.focused,
                "fullscreen_mode": n.fullscreen_mode,
                "rect": {
                    "x": n.rect.x,
                    "y": n.rect.y,
                    "width": n.rect.width,
                    "height": n.rect.height,
                },
                "nodes": [],
                "floating_nodes": [],
            })
        }

        fn output_json(&self) -> serde_json::Value {
            let children: Vec<_> = self
                .children
                .iter()
                .map(|c| match c {
                    FakeChild::Leaf(l) => Self::leaf_json(l),
                    FakeChild::Con {
                        id,
                        layout,
                        rect,
                        children,
                    } => {
                        let sub: Vec<_> = children.iter().map(Self::leaf_json).collect();
                        serde_json::json!({
                            "id": id,
                            "type": "con",
                            "layout": layout,
                            "rect": {
                                "x": rect.x,
                                "y": rect.y,
                                "width": rect.width,
                                "height": rect.height,
                            },
                            "nodes": sub,
                            "floating_nodes": [],
                        })
                    }
                })
                .collect();
            let rect = serde_json::json!({
                "x": self.parent_rect.x,
                "y": self.parent_rect.y,
                "width": self.parent_rect.width,
                "height": self.parent_rect.height,
            });
            serde_json::json!({
                "id": 5,
                "type": "output",
                "name": self.output,
                "layout": "output",
                "rect": rect,
                "nodes": [{
                    "id": 10,
                    "type": "workspace",
                    "layout": self.layout,
                    "rect": rect,
                    "nodes": children,
                    "floating_nodes": [],
                }],
                "floating_nodes": [],
            })
        }

        fn to_json(&self) -> Vec<u8> {
            let screens = [Some(self), self.away.as_deref()].into_iter().flatten();
            let outputs: Vec<_> = screens.map(Self::output_json).collect();
            serde_json::to_vec(&serde_json::json!({
                "id": 1,
                "type": "root",
                "layout": "splith",
                "rect": { "x": 0, "y": 0, "width": 1, "height": 1 },
                "nodes": outputs,
                "floating_nodes": [],
            }))
            .unwrap()
        }
    }

    pub(in crate::display) fn run_arrange(
        mut tree: FakeTree,
        request: Arrange,
    ) -> (io::Result<Option<Tiles>>, Vec<String>, FakeTree) {
        let tmp = tempfile::tempdir().unwrap();
        let sock_path = tmp.path().join("sway.sock");
        let listener = UnixListener::bind(&sock_path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut commands = Vec::new();
            loop {
                let mut header = [0u8; 14];
                if stream.read_exact(&mut header).is_err() {
                    break;
                }
                assert_eq!(&header[..6], MAGIC);
                let len = u32::from_le_bytes(header[6..10].try_into().unwrap()) as usize;
                let kind = u32::from_le_bytes(header[10..14].try_into().unwrap());
                let mut payload = vec![0u8; len];
                stream.read_exact(&mut payload).unwrap();
                let reply = match kind {
                    GET_TREE => tree.to_json(),
                    COMMAND => {
                        let cmd = String::from_utf8(payload).unwrap();
                        let ok = tree.apply(&cmd);
                        commands.push(cmd);
                        serde_json::to_vec(&serde_json::json!([{ "success": ok }])).unwrap()
                    }
                    other => panic!("unexpected IPC message kind {other}"),
                };
                let mut out = Vec::with_capacity(14 + reply.len());
                out.extend_from_slice(MAGIC);
                out.extend_from_slice(&(reply.len() as u32).to_le_bytes());
                out.extend_from_slice(&kind.to_le_bytes());
                out.extend_from_slice(&reply);
                stream.write_all(&out).unwrap();
            }
            (commands, tree)
        });
        let result = arrange(&sock_path, request);
        let (commands, final_tree) = server.join().unwrap();
        (result, commands, final_tree)
    }

    fn resize_action(action: &str) -> Option<(bool, i32)> {
        let (sign, rest) = if let Some(rest) = action.strip_prefix("resize grow ") {
            (1, rest)
        } else {
            (-1, action.strip_prefix("resize shrink ")?)
        };
        let (edge, amount) = rest.split_once(' ')?;
        let pixels: i32 = amount.strip_suffix(" px")?.parse().ok()?;
        match edge {
            "right" => Some((true, sign * pixels)),
            "down" => Some((false, sign * pixels)),
            _ => None,
        }
    }

    fn assert_numeric_id_only(cmd: &str) {
        assert!(
            !cmd.contains(';')
                && !cmd.contains('"')
                && !cmd.contains('\'')
                && !cmd.contains("Estuary")
                && !cmd.contains("Chapter")
                && !cmd.contains("exec")
                && !cmd.contains(PRIMARY)
                && !cmd.contains("view-"),
            "command leaked non-ID text: {cmd}"
        );
        let rest = cmd
            .strip_prefix("[con_id=")
            .unwrap_or_else(|| panic!("command missing [con_id=...] prefix: {cmd}"));
        let (id_str, action) = rest
            .split_once("] ")
            .unwrap_or_else(|| panic!("malformed selector: {cmd}"));
        let _id: u64 = id_str.parse().unwrap();
        let valid_action = matches!(
            action,
            "layout splith"
                | "layout splitv"
                | "splith"
                | "splitv"
                | "move left"
                | "move right"
                | "move up"
                | "move down"
                | "split none"
                | "focus"
                | "fullscreen enable"
                | "fullscreen disable"
        ) || action
            .strip_prefix("swap container with con_id ")
            .and_then(|s| s.parse::<u64>().ok())
            .is_some()
            || resize_action(action).is_some();
        assert!(valid_action, "unexpected sway action: {cmd}");
    }

    #[test]
    fn desk_round2_divider_stops_at_sways_measured_minimum() {
        let mut tree = FakeTree::new(640, 800);
        let mut layout = Layout::pair(DeskView::Write, DeskView::Read);
        layout.set_root_ratio(200);
        let (result, _, sized) = run_arrange(tree, Arrange::Layout(layout.clone(), None));
        assert_eq!(result.unwrap().unwrap().slots[0].width, 128);
        tree = sized;
        assert!(layout.set_root_ratio(150));
        let (result, _, _) = run_arrange(tree, Arrange::Layout(layout.clone(), None));
        assert_eq!(result.unwrap().unwrap().slots[0].width, 100);
        assert_eq!(layout.pair_ratio(), Some(150));
    }

    #[test]
    fn desk_review_moving_the_second_divider_keeps_the_first_in_place() {
        let tree = FakeTree::with_count(600, 800, 3);
        let layout = Layout {
            root: LayoutNode::Container {
                orientation: Orientation::Horizontal,
                display: crate::app::layout::DisplayMode::Split,
                shares: vec![333, 383, 284],
                children: vec![
                    LayoutNode::leaf(DeskView::Write),
                    LayoutNode::leaf(DeskView::Read),
                    LayoutNode::leaf(DeskView::Outline),
                ],
            },
            focus: DeskView::Read,
            book: None,
            screens: Default::default(),
        };
        let (result, commands, _) = run_arrange(tree, Arrange::Layout(layout, None));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.slots[1].x, 200, "{commands:?}");
        assert_eq!(tiles.slots[2].x, 430, "{commands:?}");
    }

    #[test]
    fn desk_review_reorients_a_nested_split_in_place() {
        let mut tree = FakeTree::with_count(1200, 800, 3);
        assert!(tree.apply("[con_id=202] splith"));
        assert!(tree.apply("[con_id=303] move left"));
        let layout = Layout {
            root: LayoutNode::container(
                Orientation::Horizontal,
                vec![
                    LayoutNode::leaf(DeskView::Write),
                    LayoutNode::container(
                        Orientation::Vertical,
                        vec![
                            LayoutNode::leaf(DeskView::Read),
                            LayoutNode::leaf(DeskView::Outline),
                        ],
                    ),
                ],
            ),
            focus: DeskView::Read,
            book: None,
            screens: Default::default(),
        };
        let (result, commands, _) = run_arrange(tree, Arrange::Layout(layout, None));
        assert!(result.is_ok(), "{result:?}, {commands:?}");
        assert_eq!(
            commands,
            ["[con_id=202] layout splitv", "[con_id=202] focus"]
        );
    }

    #[test]
    fn desk_review_reparents_from_the_edge_of_a_same_axis_group() {
        let mut tree = FakeTree::with_count(1200, 800, 3);
        assert!(tree.apply("[con_id=101] splith"));
        assert!(tree.apply("[con_id=202] move left"));
        let layout = Layout {
            root: LayoutNode::container(
                Orientation::Horizontal,
                vec![
                    LayoutNode::leaf(DeskView::Write),
                    LayoutNode::container(
                        Orientation::Vertical,
                        vec![
                            LayoutNode::leaf(DeskView::Read),
                            LayoutNode::leaf(DeskView::Outline),
                        ],
                    ),
                ],
            ),
            focus: DeskView::Read,
            book: None,
            screens: Default::default(),
        };
        let (result, commands, _) = run_arrange(tree, Arrange::Layout(layout, None));
        let tiles = result.unwrap().unwrap();
        assert_eq!(
            commands[..2],
            ["[con_id=202] move right", "[con_id=101] split none"]
        );
        assert_eq!(tiles.slots[2].y, 400);
    }

    #[test]
    fn desk_review_missing_workspace_error_reports_the_workspace_check() {
        let tree = FakeTree::with_count(1200, 800, 3);
        let layout = Layout::pair(DeskView::Write, DeskView::Read);
        let (result, _, _) = run_arrange(tree, Arrange::Layout(layout, None));
        let error = result.unwrap_err().to_string();
        let (_, location) = error.rsplit_once("sway.rs:").unwrap();
        let line: usize = location.trim_end_matches(')').parse().unwrap();
        assert!(
            include_str!("sway.rs")
                .lines()
                .nth(line - 1)
                .unwrap()
                .contains("find_workspace"),
            "{error}",
        );
    }

    #[test]
    fn arrange_two_views_on_both_axes_uses_numeric_ids_and_edge_resizes() {
        let mut tree = FakeTree::new(1000, 600);
        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            for ratio in [500u16, 600, 700] {
                let layout = Layout {
                    root: LayoutNode::Container {
                        orientation,
                        display: crate::app::layout::DisplayMode::Split,
                        shares: vec![ratio, 1000 - ratio],
                        children: vec![
                            LayoutNode::leaf(DeskView::Write),
                            LayoutNode::leaf(DeskView::Read),
                        ],
                    },
                    focus: DeskView::Write,
                    book: Some("a".repeat(64)),
                    screens: Default::default(),
                };
                let (result, commands, next_tree) =
                    run_arrange(tree, Arrange::Layout(layout, None));
                let tiles = result.unwrap().unwrap();
                for cmd in &commands {
                    assert_numeric_id_only(cmd);
                }
                assert_eq!(tiles.focus, 0);
                assert_eq!(tiles.outputs, vec![("eDP-1".into(), 1000, 600)]);
                if orientation == Orientation::Horizontal {
                    assert_eq!(tiles.slots[0].width, 1000 * u32::from(ratio) / 1000);
                } else {
                    assert_eq!(tiles.slots[0].height, 600 * u32::from(ratio) / 1000);
                }
                tree = next_tree;
            }
        }
    }

    #[test]
    fn arrange_three_views_nested_write_beside_read_over_outline() {
        let tree = FakeTree::with_count(1200, 800, 3);
        let layout = Layout {
            root: LayoutNode::container(
                Orientation::Horizontal,
                vec![
                    LayoutNode::leaf(DeskView::Write),
                    LayoutNode::container(
                        Orientation::Vertical,
                        vec![
                            LayoutNode::leaf(DeskView::Read),
                            LayoutNode::leaf(DeskView::Outline),
                        ],
                    ),
                ],
            ),
            focus: DeskView::Write,
            book: None,
            screens: Default::default(),
        };

        let (result, commands, final_tree) = run_arrange(tree, Arrange::Layout(layout, None));
        let tiles = result.unwrap().unwrap();
        for cmd in &commands {
            assert_numeric_id_only(cmd);
        }
        assert_eq!(tiles.slots.len(), 3);
        assert_eq!(tiles.focus, 0);
        assert_eq!(final_tree.focused_id(), Some(101));
        // Slot 0 (Write) is left half; slots 1 and 2 (Read over Outline) share the right half.
        assert_eq!(tiles.slots[0].x, 0);
        assert_eq!(tiles.slots[0].width, 600);
        assert_eq!(tiles.slots[0].height, 800);
        assert_eq!(tiles.slots[1].x, 600);
        assert_eq!(tiles.slots[1].y, 0);
        assert_eq!(tiles.slots[1].height, 400);
        assert_eq!(tiles.slots[2].x, 600);
        assert_eq!(tiles.slots[2].y, 400);
        assert_eq!(tiles.slots[2].height, 400);
    }

    #[test]
    fn closing_three_views_to_two_undoes_the_split_sway_leaves_behind() {
        // After view-2 closes, sway 1.12 keeps the split that held it: Write | splitv[Outline].
        let mut tree = FakeTree::with_count(1200, 800, 2);
        let FakeChild::Leaf(survivor) = tree.children.remove(1) else {
            unreachable!();
        };
        tree.children.push(FakeChild::Con {
            id: 500,
            layout: "splitv".into(),
            rect: Rect::default(),
            children: vec![survivor],
        });
        tree.next_con_id = 501;
        tree.relayout_equal();
        let layout = Layout {
            root: LayoutNode::container(
                Orientation::Horizontal,
                vec![
                    LayoutNode::leaf(DeskView::Write),
                    LayoutNode::leaf(DeskView::Outline),
                ],
            ),
            focus: DeskView::Write,
            book: None,
            screens: Default::default(),
        };

        let (result, commands, _) = run_arrange(tree, Arrange::Layout(layout, None));
        let tiles = result.unwrap().unwrap();
        assert!(
            !commands
                .iter()
                .any(|cmd| cmd.contains("swap container with con_id 500")),
            "{commands:?}"
        );
        assert_eq!(tiles.slots.len(), 2);
        assert_eq!(tiles.slots[0].width, 600);
        assert_eq!(tiles.slots[1].x, 600);
        assert_eq!(tiles.slots[1].height, 800);
    }

    #[test]
    fn arrange_four_views_two_by_two_grid() {
        let tree = FakeTree::with_count(1200, 800, 4);
        let layout = Layout {
            root: LayoutNode::container(
                Orientation::Horizontal,
                vec![
                    LayoutNode::container(
                        Orientation::Vertical,
                        vec![
                            LayoutNode::leaf(DeskView::Write),
                            LayoutNode::leaf(DeskView::Outline),
                        ],
                    ),
                    LayoutNode::container(
                        Orientation::Vertical,
                        vec![
                            LayoutNode::leaf(DeskView::Read),
                            LayoutNode::leaf(DeskView::Study),
                        ],
                    ),
                ],
            ),
            focus: DeskView::Study,
            book: None,
            screens: Default::default(),
        };
        let (result, commands, final_tree) = run_arrange(tree, Arrange::Layout(layout, None));
        let tiles = result.unwrap().unwrap();
        for cmd in &commands {
            assert_numeric_id_only(cmd);
        }
        assert_eq!(tiles.slots.len(), 4);
        assert_eq!(tiles.focus, 3);
        assert_eq!(final_tree.focused_id(), Some(404));
        assert_eq!(tiles.slots[0].width, 600);
        assert_eq!(tiles.slots[0].height, 400);
        assert_eq!(tiles.slots[3].x, 600);
        assert_eq!(tiles.slots[3].y, 400);
    }

    #[test]
    fn arrange_retries_once_on_transient_mismatch_and_fails_on_persistent_mismatch() {
        let mut tree = FakeTree::new(1000, 600);
        tree.fail_first_focus = true;
        let mut layout = Layout::pair(DeskView::Write, DeskView::Read);
        layout.focus = DeskView::Read;
        let (result, _, final_tree) = run_arrange(tree, Arrange::Layout(layout.clone(), None));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.focus, 1);
        assert_eq!(final_tree.focused_id(), Some(202));

        let mut broken = FakeTree::new(1000, 600);
        broken.ignore_focus = true;
        let (result, _, _) = run_arrange(broken, Arrange::Layout(layout, None));
        assert!(result.is_err());
    }

    #[test]
    fn solo_checks_that_the_keyboard_came_back() {
        for ignored in [true, false] {
            let mut tree = FakeTree::with_count(640, 800, 1);
            tree.all_leaves_mut()[0].focused = false;
            tree.ignore_focus = ignored;
            let (result, _, tree) = run_arrange(
                tree,
                Arrange::Solo {
                    fullscreen: false,
                    screen: None,
                },
            );
            assert_eq!(result.is_err(), ignored);
            assert_eq!(tree.focused_id(), (!ignored).then_some(101));
        }
    }

    #[test]
    fn desk_round4_solo_confirms_the_connected_outputs() {
        let (result, _, _) = run_arrange(
            FakeTree::with_count(640, 800, 1),
            Arrange::Solo {
                fullscreen: true,
                screen: None,
            },
        );
        assert_eq!(
            result.unwrap().unwrap().outputs,
            [("eDP-1".into(), 640, 800)]
        );
    }

    #[test]
    fn desk_round4_one_pixel_transfer_unblocks_the_next_divider() {
        let mut tree = FakeTree::with_count(640, 800, 3);
        assert!(tree.apply("[con_id=101] resize shrink right 112 px"));
        assert!(tree.apply("[con_id=202] resize shrink right 194 px"));
        let layout = Layout {
            root: LayoutNode::Container {
                orientation: Orientation::Horizontal,
                display: crate::app::layout::DisplayMode::Split,
                shares: vec![108, 155, 737],
                children: vec![
                    LayoutNode::leaf(DeskView::Write),
                    LayoutNode::leaf(DeskView::Read),
                    LayoutNode::leaf(DeskView::Outline),
                ],
            },
            focus: DeskView::Read,
            book: None,
            screens: Default::default(),
        };
        let (result, commands, _) = run_arrange(tree, Arrange::Layout(layout, None));
        let tiles = result
            .unwrap_or_else(|error| panic!("{error}: {commands:?}"))
            .unwrap();
        assert_eq!(
            tiles.slots.iter().map(|r| r.width).collect::<Vec<_>>(),
            [100, 100, 440]
        );
    }

    #[test]
    fn desk_round8_divider_stops_at_the_adjacent_tiles() {
        use crate::app::layout::{Command, Direction, DisplayMode, Mode, State, ViewRect};

        for (orientation, direction, width, height, shares, before, after, nested) in [
            (
                Orientation::Horizontal,
                Direction::Right,
                640,
                800,
                [150, 150, 700],
                [100, 100, 440],
                [100, 100, 440],
                false,
            ),
            (
                Orientation::Horizontal,
                Direction::Right,
                640,
                800,
                [150, 200, 650],
                [100, 124, 416],
                [124, 100, 416],
                false,
            ),
            (
                Orientation::Horizontal,
                Direction::Right,
                640,
                800,
                [234, 313, 453],
                [150, 200, 290],
                [182, 168, 290],
                false,
            ),
            (
                Orientation::Vertical,
                Direction::Down,
                640,
                400,
                [150, 150, 700],
                [60, 60, 280],
                [60, 60, 280],
                false,
            ),
            (
                Orientation::Vertical,
                Direction::Down,
                640,
                400,
                [150, 185, 665],
                [60, 74, 266],
                [74, 60, 266],
                true,
            ),
        ] {
            let split = LayoutNode::Container {
                orientation,
                display: DisplayMode::Split,
                shares: shares.to_vec(),
                children: [DeskView::Write, DeskView::Outline, DeskView::Read]
                    .into_iter()
                    .map(LayoutNode::leaf)
                    .collect(),
            };
            let layout = Layout {
                root: if nested {
                    LayoutNode::container(
                        Orientation::Horizontal,
                        vec![LayoutNode::leaf(DeskView::Study), split],
                    )
                } else {
                    split
                },
                focus: DeskView::Write,
                book: None,
                screens: Default::default(),
            };
            let (result, _, tree) = run_arrange(
                FakeTree::with_count(width, height, layout.leaf_count()),
                Arrange::Layout(layout.clone(), None),
            );
            let slots = result.unwrap().unwrap().slots;
            let spans = |slots: &[Rect]| {
                slots[usize::from(nested)..]
                    .iter()
                    .map(|r| axis(*r, orientation))
                    .collect::<Vec<_>>()
            };
            assert_eq!(spans(&slots), before);
            let mut state = State::default();
            state.available = true;
            state.mode = Mode::Pair;
            state.saved = Some(layout.clone());
            state.confirm_rects(
                &layout,
                layout
                    .views()
                    .into_iter()
                    .zip(slots)
                    .map(|(view, r)| {
                        (
                            view,
                            ViewRect {
                                x: r.x.into(),
                                y: r.y.into(),
                                width: r.width.into(),
                                height: r.height.into(),
                            },
                        )
                    })
                    .collect(),
            );
            state.command(Command::Move(direction), DeskView::Write);
            let (result, commands, _) =
                run_arrange(tree, Arrange::Layout(state.saved.unwrap(), None));
            assert_eq!(spans(&result.unwrap().unwrap().slots), after);
            assert_eq!(state.pending, before != after);
            if before == after {
                assert!(!commands.iter().any(|cmd| cmd.contains("resize")));
            }
        }
    }

    #[test]
    fn a_kept_divider_gives_way_before_a_tile_is_squeezed() {
        // Four tiles over 2544 px. The second divider moves left to 580 and the third could
        // stay at 679, but that leaves 99 px for the tile between them.
        let mut edges = vec![(380, 379, true), (580, 392, false), (780, 679, true)];
        give_way(&mut edges, &[200; 4], 0, 2544);
        assert_eq!(
            edges,
            [(380, 379, true), (580, 392, false), (780, 679, false)]
        );
        // With room to spare nothing else moves.
        let mut edges = vec![(500, 501, true), (900, 700, false), (1500, 1501, true)];
        let kept = edges.clone();
        give_way(&mut edges, &[200; 4], 0, 2544);
        assert_eq!(edges, kept);
    }

    #[test]
    fn rc36_cr242_016_unrepresentable_neighbour_stays_put() {
        let axis = Orientation::Horizontal;
        let views = [
            DeskView::Write,
            DeskView::Read,
            DeskView::Outline,
            DeskView::Study,
        ];
        let children = [
            LayoutNode::leaf(views[0]),
            LayoutNode::container(
                axis,
                vec![LayoutNode::leaf(views[1]), LayoutNode::leaf(views[2])],
            ),
            LayoutNode::leaf(views[3]),
        ];
        for total in [1360, 1366, 1367] {
            let mut shares = [500, 100, 400];
            let before = effective_spans(total, axis, &shares, &children).unwrap();
            let mut x = 0;
            let rects = views
                .into_iter()
                .zip([before[0], 100, 100, before[2]])
                .map(|(view, w)| {
                    let width = i64::from(w);
                    let rect = ViewRect {
                        x,
                        y: 0,
                        width,
                        height: 768,
                    };
                    x += width;
                    (view, rect)
                })
                .collect::<Vec<_>>();
            assert!(
                move_divider_shares(axis, &children, &mut shares, 0, 450, &rects, true),
                "{total}"
            );
            assert!(same_edge_share(
                before[0] + before[1],
                total,
                shares[0] + shares[1]
            ));
            assert!(!same_edge_share(before[0], total, shares[0]));
        }
    }

    #[test]
    fn desk_round9_clamped_resize_keeps_untouched_divider_shares() {
        use crate::app::layout::ViewRect;

        let make_rects = |views: &[DeskView], widths: &[u32]| {
            let mut x = 0i64;
            views
                .iter()
                .zip(widths)
                .map(|(&view, &width)| {
                    let rect = ViewRect {
                        x,
                        y: 0,
                        width: i64::from(width),
                        height: 800,
                    };
                    x += i64::from(width);
                    (view, rect)
                })
                .collect::<Vec<_>>()
        };

        // 1. Clamped resize on a 312 px desk preserves the untouched first share.
        let three = [DeskView::Write, DeskView::Outline, DeskView::Read];
        let three_nodes: Vec<_> = three.into_iter().map(LayoutNode::leaf).collect();
        let mut shares = [50u16, 400, 550];
        let before = effective_spans(312, Orientation::Horizontal, &shares, &three_nodes).unwrap();
        assert_eq!(before, [100, 100, 112]);
        let rects = make_rects(&three, &before);
        assert!(move_divider_shares(
            Orientation::Horizontal,
            &three_nodes,
            &mut shares,
            1,
            450,
            &rects,
            true,
        ));
        assert_eq!(shares[0], 50);
        assert_eq!(
            effective_spans(312, Orientation::Horizontal, &shares, &three_nodes),
            Some(vec![100, 112, 100])
        );
        assert_eq!(
            effective_spans(1600, Orientation::Horizontal, &shares, &three_nodes).unwrap()[0],
            100
        );

        // 2. Moving away from a clamped edge on a 640 px desk preserves the untouched first share.
        let mut shares = [50u16, 800, 150];
        let before = effective_spans(640, Orientation::Horizontal, &shares, &three_nodes).unwrap();
        assert_eq!(before, [100, 440, 100]);
        let rects = make_rects(&three, &before);
        assert!(move_divider_shares(
            Orientation::Horizontal,
            &three_nodes,
            &mut shares,
            1,
            750,
            &rects,
            true,
        ));
        assert_eq!(shares, [50, 744, 206]);
        assert_eq!(
            effective_spans(640, Orientation::Horizontal, &shares, &three_nodes),
            Some(vec![100, 408, 132])
        );
        assert_eq!(
            effective_spans(1600, Orientation::Horizontal, &shares, &three_nodes).unwrap()[0],
            100
        );

        // 3. Untouched trailing shares are preserved in a 4-tile layout.
        let four = [
            DeskView::Write,
            DeskView::Outline,
            DeskView::Read,
            DeskView::Study,
        ];
        let four_nodes: Vec<_> = four.into_iter().map(LayoutNode::leaf).collect();
        let mut shares = [150u16, 750, 50, 50];
        let before = effective_spans(640, Orientation::Horizontal, &shares, &four_nodes).unwrap();
        assert_eq!(before, [100, 340, 100, 100]);
        let rects = make_rects(&four, &before);
        assert!(move_divider_shares(
            Orientation::Horizontal,
            &four_nodes,
            &mut shares,
            0,
            200,
            &rects,
            true,
        ));
        assert_eq!(shares[2], 50);
        assert_eq!(shares[3], 50);
        assert_eq!(
            effective_spans(640, Orientation::Horizontal, &shares, &four_nodes),
            Some(vec![132, 308, 100, 100])
        );

        // 4. An untouched divider that un-clamps still gets updated so its edge stays fixed.
        let mut shares = [400u16, 50, 550];
        let before = effective_spans(640, Orientation::Horizontal, &shares, &three_nodes).unwrap();
        assert_eq!(before, [256, 100, 284]);
        let rects = make_rects(&three, &before);
        assert!(move_divider_shares(
            Orientation::Horizontal,
            &three_nodes,
            &mut shares,
            0,
            350,
            &rects,
            true,
        ));
        assert_eq!(
            effective_spans(640, Orientation::Horizontal, &shares, &three_nodes),
            Some(vec![224, 132, 284])
        );
    }

    #[test]
    fn arrange_focus_mode_and_solo_use_numeric_ids() {
        let tree = FakeTree::new(960, 560);
        let mut layout = Layout::pair(DeskView::Write, DeskView::Read);
        layout.focus = DeskView::Read;

        let (result, commands, tree) = run_arrange(tree, Arrange::Layout(layout.clone(), Some(1)));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.focus, 1);
        for cmd in &commands {
            assert_numeric_id_only(cmd);
        }

        let (result, commands, tree) = run_arrange(tree, Arrange::Layout(layout, None));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.focus, 1);
        assert!(commands.contains(&"[con_id=202] fullscreen disable".to_string()));

        // The keyboard was in the other view. The one that's left gets it.
        let (result, commands, tree) = run_arrange(
            tree,
            Arrange::Solo {
                fullscreen: true,
                screen: None,
            },
        );
        assert_eq!(result.unwrap().unwrap().slots.len(), 1);
        assert_eq!(
            commands,
            ["[con_id=101] focus", "[con_id=101] fullscreen enable"]
        );
        assert_eq!(tree.focused_id(), Some(101));
    }

    #[test]
    fn arrange_swaps_misordered_containers_and_moves_divider() {
        let mut tree = FakeTree::new(1000, 600);
        tree.children.swap(0, 1);
        tree.relayout_equal();

        let mut layout = Layout::pair(DeskView::Read, DeskView::Write);
        assert!(layout.set_root_ratio(550));
        layout.focus = DeskView::Write;

        let (result, commands, final_tree) = run_arrange(tree, Arrange::Layout(layout, None));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.focus, 1);
        assert_eq!(final_tree.focused_id(), Some(202));
        assert_eq!(tiles.slots[0].width, 550);
        for cmd in &commands {
            assert_numeric_id_only(cmd);
        }
    }

    /// Write and read on the laptop, Outline on the screen beside it, from a saved record.
    fn over_two_screens() -> Layout {
        let layout: Layout = serde_json::from_value(serde_json::json!({
            "root": LayoutNode::Leaf { view: DeskView::Outline, tabs: None },
            "focus": DeskView::Outline,
            "screens": {
                "here": "HDMI-A-1",
                "away": { "eDP-1": Layout::pair(DeskView::Write, DeskView::Read).root },
            },
        }))
        .unwrap();
        assert!(layout.valid());
        layout
    }

    #[test]
    fn box_focus_arranges_the_other_screen() {
        let mut pair = Layout::pair(DeskView::Write, DeskView::Read);
        assert!(pair.set_root_ratio(650));
        let layout: Layout = serde_json::from_value(serde_json::json!({
            "root": LayoutNode::Leaf { view: DeskView::Outline, tabs: None },
            "focus": DeskView::Outline,
            "screens": { "here":"HDMI-A-1","away":{"eDP-1":pair.root} },
        }))
        .unwrap();
        let tree = FakeTree::with_count(1280, 800, 3).with_second_screen();
        let (result, _, _) = run_arrange(tree, Arrange::Layout(layout, Some(0)));
        assert_eq!(result.unwrap().unwrap().slots[1].width, 832);
    }

    #[test]
    fn views_go_to_their_own_screens_and_stay_there() {
        let layout = over_two_screens();
        // By name: the HDMI screen's window is the first.
        assert_eq!(layout.views()[0], DeskView::Outline);
        let tree = FakeTree::with_count(1280, 800, 3).with_second_screen();
        let (result, commands, tree) = run_arrange(tree, Arrange::Layout(layout.clone(), None));
        let tiles = result.unwrap().unwrap();
        assert_eq!((tiles.focus, &*tiles.on), (0, "HDMI-A-1"));
        assert_eq!((tiles.total.x, tiles.total.width), (1280, 1920));
        assert_eq!(tiles.outputs.len(), 2);
        assert_eq!((tiles.slots[0].x, tiles.slots[0].width), (1280, 1920));
        assert_eq!((tiles.slots[1].x, tiles.slots[1].width), (0, 640));
        let moves = |commands: &[String]| {
            let to = |command: &&String| command.contains("move container to output");
            commands.iter().filter(to).count()
        };
        assert_eq!(moves(&commands), 1, "{commands:?}");

        // Again, and nothing has to move.
        let (result, commands, tree) = run_arrange(tree, Arrange::Layout(layout.clone(), None));
        result.unwrap();
        assert_eq!(moves(&commands), 0, "{commands:?}");

        // Focus mode covers one screen and leaves the other.
        let (result, _, tree) = run_arrange(tree, Arrange::Layout(layout, Some(0)));
        assert_eq!(result.unwrap().unwrap().on, "HDMI-A-1");
        assert!(
            tree.all_leaves()
                .iter()
                .all(|leaf| leaf.fullscreen_mode == 0)
        );
        assert_eq!(tree.away.unwrap().all_leaves()[0].fullscreen_mode, 1);
    }

    #[test]
    fn a_screen_that_isnt_there_is_refused() {
        let layout = over_two_screens();
        let tree = FakeTree::with_count(1280, 800, 3);
        let (result, commands, _) = run_arrange(tree, Arrange::Layout(layout, None));
        assert!(result.is_err());
        assert!(commands.is_empty(), "{commands:?}");
    }

    #[test]
    fn one_view_goes_to_the_screen_it_was_put_on() {
        let tree = FakeTree::with_count(1280, 800, 1).with_second_screen();
        let request = Arrange::Solo {
            fullscreen: false,
            screen: Some("HDMI-A-1".into()),
        };
        let (result, _, tree) = run_arrange(tree, request);
        let tiles = result.unwrap().unwrap();
        assert_eq!((&*tiles.on, tiles.slots[0].width), ("HDMI-A-1", 1920));
        let there = tree.away.unwrap();
        assert_eq!(there.focused_id(), Some(101), "the keyboard came along");
    }
}
