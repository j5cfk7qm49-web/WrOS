//! Bounded transactions against the current user's sway process.
use std::io::{self, Read, Write};
use std::mem::{offset_of, size_of};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::app::pair::{Orientation, Pair};

pub const PRIMARY: &str = "wros.grimoire";
pub const COMPANION: &str = "wros.grimoire.companion";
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
    #[serde(rename = "type")]
    kind: String,
    layout: String,
    focused: bool,
    fullscreen_mode: u8,
    rect: Rect,
    nodes: Vec<Node>,
    floating_nodes: Vec<Node>,
}

#[derive(Clone, Copy, Debug)]
pub struct Tiles {
    pub slots: [Rect; 2],
    pub focus: usize,
    pub total: Rect,
}

pub enum Arrange {
    Pair(Pair, Option<usize>),
    Solo,
}

fn failure() -> io::Error {
    io::Error::other("unexpected sway layout")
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
        }
        let reply: Vec<Reply> =
            serde_json::from_slice(&self.request(COMMAND, command)?).map_err(io::Error::other)?;
        if reply.is_empty() || !reply.iter().all(|reply| reply.success) {
            return Err(failure());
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

fn siblings(tree: &Node, ids: [u64; 2]) -> Option<&Node> {
    if tree.nodes.len() == 2
        && tree.nodes.iter().all(|node| ids.contains(&node.id))
        && tree.floating_nodes.is_empty()
        && matches!(tree.kind.as_str(), "workspace" | "con")
    {
        Some(tree)
    } else {
        tree.nodes.iter().find_map(|node| siblings(node, ids))
    }
}

fn target(id: u64, action: &str) -> String {
    format!("[con_id={id}] {action}")
}

fn axis(rect: Rect, orientation: Orientation) -> u32 {
    match orientation {
        Orientation::Horizontal => rect.width,
        Orientation::Vertical => rect.height,
    }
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

pub fn arrange(socket: &Path, request: Arrange) -> io::Result<Option<Tiles>> {
    let deadline = Instant::now() + DEADLINE;
    let mut conn = Connection {
        socket: connect(socket)?,
        deadline,
    };
    let tree = conn.tree()?;
    let primary = one(&tree, PRIMARY)?;
    let Arrange::Pair(pair, wide) = request else {
        conn.command(&target(primary.id, "fullscreen enable"))?;
        return Ok(None);
    };
    let companion = one(&tree, COMPANION)?;
    let ids = [primary.id, companion.id];
    let parent = siblings(&tree, ids).ok_or_else(failure)?;
    if !pair.fits(parent.rect.width, parent.rect.height) {
        return Ok(None);
    }
    let focus = ids[pair.focus_slot()];
    if let Some(slot) = wide {
        conn.command(&target(ids[1 - slot], "fullscreen disable"))?;
        conn.command(&target(ids[slot], "fullscreen enable"))?;
    } else {
        if primary.fullscreen_mode != 0 {
            conn.command(&target(primary.id, "fullscreen disable"))?;
        }
        if companion.fullscreen_mode != 0 {
            conn.command(&target(companion.id, "fullscreen disable"))?;
        }
        let layout = match pair.orientation {
            Orientation::Horizontal => "splith",
            Orientation::Vertical => "splitv",
        };
        if parent.layout != layout {
            conn.command(&target(primary.id, &format!("layout {layout}")))?;
        }
        let ordered = conn.tree()?;
        let row = siblings(&ordered, ids).ok_or_else(failure)?;
        if row.nodes[0].id != primary.id {
            conn.command(&target(
                primary.id,
                &format!("swap container with con_id {}", companion.id),
            ))?;
        }

        let span = axis(row.rect, pair.orientation);
        let Some(pixels) = pair.first_pixels(span) else {
            return Ok(None);
        };
        let axis_name = match pair.orientation {
            Orientation::Horizontal => "width",
            Orientation::Vertical => "height",
        };
        if axis(one(&ordered, PRIMARY)?.rect, pair.orientation).abs_diff(pixels) > 1 {
            conn.command(&target(
                primary.id,
                &format!("resize set {axis_name} {pixels} px"),
            ))?;
        }
    }
    conn.command(&target(focus, "focus"))?;
    let checked = conn.tree()?;
    let first = one(&checked, PRIMARY)?;
    let second = one(&checked, COMPANION)?;
    let root = siblings(&checked, ids).ok_or_else(failure)?;
    let slots = [first.rect, second.rect];
    let focused = match (first.focused, second.focused) {
        (true, false) => Some(0),
        (false, true) => Some(1),
        _ => None,
    };
    if focused != Some(pair.focus_slot()) {
        return Err(failure());
    }
    if let Some(slot) = wide {
        if [first, second][slot].fullscreen_mode == 0 {
            return Err(failure());
        }
    } else {
        let expected = pair
            .first_pixels(axis(root.rect, pair.orientation))
            .ok_or_else(failure)?;
        let (layout, first_at, next_at) = match pair.orientation {
            Orientation::Horizontal => ("splith", first.rect.x, second.rect.x),
            Orientation::Vertical => ("splitv", first.rect.y, second.rect.y),
        };
        if root.layout != layout
            || i64::from(first_at) + i64::from(axis(first.rect, pair.orientation))
                != i64::from(next_at)
            || root.nodes[0].id != primary.id
            || first.fullscreen_mode != 0
            || second.fullscreen_mode != 0
            || axis(first.rect, pair.orientation).abs_diff(expected) > 2
            || slots
                .iter()
                .any(|rect| rect.width < 34 * 8 || rect.height < 10 * 16)
        {
            return Err(failure());
        }
    }
    Ok(Some(Tiles {
        slots,
        focus: pair.focus_slot(),
        total: root.rect,
    }))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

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

    use crate::app::outline::DeskView;
    use std::os::unix::net::UnixListener;

    #[derive(Clone)]
    struct FakeNode {
        id: u64,
        pid: u32,
        app_id: String,
        name: String,
        focused: bool,
        fullscreen_mode: u8,
        rect: Rect,
    }

    #[derive(Clone)]
    pub(in crate::display) struct FakeTree {
        layout: String,
        parent_rect: Rect,
        nodes: Vec<FakeNode>,
        fail_commands: bool,
        ignore_focus: bool,
    }

    impl FakeTree {
        pub(in crate::display) fn new(width: u32, height: u32) -> Self {
            let pid = std::process::id();
            let first_w = width / 2;
            Self {
                layout: "splith".into(),
                parent_rect: Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                },
                nodes: vec![
                    FakeNode {
                        id: 101,
                        pid,
                        app_id: PRIMARY.into(),
                        name: "Along the Estuary; exec sh -c pwn".into(),
                        focused: true,
                        fullscreen_mode: 0,
                        rect: Rect {
                            x: 0,
                            y: 0,
                            width: first_w,
                            height,
                        },
                    },
                    FakeNode {
                        id: 202,
                        pid,
                        app_id: COMPANION.into(),
                        name: "Chapter 1 [con_id=999] kill".into(),
                        focused: false,
                        fullscreen_mode: 0,
                        rect: Rect {
                            x: first_w as i32,
                            y: 0,
                            width: width - first_w,
                            height,
                        },
                    },
                ],
                fail_commands: false,
                ignore_focus: false,
            }
        }

        fn relayout_equal(&mut self) {
            if self.nodes.len() != 2 {
                return;
            }
            let r = self.parent_rect;
            if self.layout == "splith" {
                let first = r.width / 2;
                self.nodes[0].rect = Rect {
                    x: r.x,
                    y: r.y,
                    width: first,
                    height: r.height,
                };
                self.nodes[1].rect = Rect {
                    x: r.x + first as i32,
                    y: r.y,
                    width: r.width - first,
                    height: r.height,
                };
            } else {
                let first = r.height / 2;
                self.nodes[0].rect = Rect {
                    x: r.x,
                    y: r.y,
                    width: r.width,
                    height: first,
                };
                self.nodes[1].rect = Rect {
                    x: r.x,
                    y: r.y + first as i32,
                    width: r.width,
                    height: r.height - first,
                };
            }
        }

        pub(in crate::display) fn focused_id(&self) -> Option<u64> {
            self.nodes
                .iter()
                .find(|node| node.focused)
                .map(|node| node.id)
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
            if let Some(layout) = action.strip_prefix("layout ") {
                self.layout = layout.into();
                self.relayout_equal();
                return true;
            }
            if let Some(other_str) = action.strip_prefix("swap container with con_id ") {
                let Ok(other) = other_str.parse::<u64>() else {
                    return false;
                };
                if let (Some(a), Some(b)) = (
                    self.nodes.iter().position(|n| n.id == id),
                    self.nodes.iter().position(|n| n.id == other),
                ) {
                    self.nodes.swap(a, b);
                    self.relayout_equal();
                    return true;
                }
                return false;
            }
            if let Some(px_str) = action
                .strip_prefix("resize set width ")
                .and_then(|s| s.strip_suffix(" px"))
            {
                let Ok(px) = px_str.parse::<u32>() else {
                    return false;
                };
                let r = self.parent_rect;
                if self.nodes.len() == 2 && self.nodes[0].id == id && px < r.width {
                    self.nodes[0].rect = Rect {
                        x: r.x,
                        y: r.y,
                        width: px,
                        height: r.height,
                    };
                    self.nodes[1].rect = Rect {
                        x: r.x + px as i32,
                        y: r.y,
                        width: r.width - px,
                        height: r.height,
                    };
                    return true;
                }
                return false;
            }
            if let Some(px_str) = action
                .strip_prefix("resize set height ")
                .and_then(|s| s.strip_suffix(" px"))
            {
                let Ok(px) = px_str.parse::<u32>() else {
                    return false;
                };
                let r = self.parent_rect;
                if self.nodes.len() == 2 && self.nodes[0].id == id && px < r.height {
                    self.nodes[0].rect = Rect {
                        x: r.x,
                        y: r.y,
                        width: r.width,
                        height: px,
                    };
                    self.nodes[1].rect = Rect {
                        x: r.x,
                        y: r.y + px as i32,
                        width: r.width,
                        height: r.height - px,
                    };
                    return true;
                }
                return false;
            }
            if action == "focus" {
                if !self.ignore_focus {
                    for node in &mut self.nodes {
                        node.focused = node.id == id;
                    }
                }
                return true;
            }
            if action == "fullscreen enable" {
                if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) {
                    node.fullscreen_mode = 1;
                    return true;
                }
                return false;
            }
            if action == "fullscreen disable" {
                if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) {
                    node.fullscreen_mode = 0;
                    return true;
                }
                return false;
            }
            false
        }

        fn to_json(&self) -> Vec<u8> {
            let children: Vec<_> = self
                .nodes
                .iter()
                .map(|n| {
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
                })
                .collect();
            let root = serde_json::json!({
                "id": 1,
                "type": "root",
                "layout": "splith",
                "rect": {
                    "x": self.parent_rect.x,
                    "y": self.parent_rect.y,
                    "width": self.parent_rect.width,
                    "height": self.parent_rect.height,
                },
                "nodes": [{
                    "id": 10,
                    "type": "workspace",
                    "layout": self.layout,
                    "rect": {
                        "x": self.parent_rect.x,
                        "y": self.parent_rect.y,
                        "width": self.parent_rect.width,
                        "height": self.parent_rect.height,
                    },
                    "nodes": children,
                    "floating_nodes": [],
                }],
                "floating_nodes": [],
            });
            serde_json::to_vec(&root).unwrap()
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

    fn assert_numeric_id_only(cmd: &str, allowed_ids: &[u64]) {
        assert!(
            !cmd.contains(';')
                && !cmd.contains('"')
                && !cmd.contains('\'')
                && !cmd.contains("Estuary")
                && !cmd.contains("Chapter")
                && !cmd.contains("exec")
                && !cmd.contains(PRIMARY)
                && !cmd.contains(COMPANION),
            "command leaked non-ID text: {cmd}"
        );
        let rest = cmd
            .strip_prefix("[con_id=")
            .unwrap_or_else(|| panic!("command missing [con_id=...] prefix: {cmd}"));
        let (id_str, action) = rest
            .split_once("] ")
            .unwrap_or_else(|| panic!("malformed selector: {cmd}"));
        let id: u64 = id_str.parse().unwrap();
        assert!(allowed_ids.contains(&id), "unverified id {id} in {cmd}");
        let valid_action = matches!(
            action,
            "layout splith"
                | "layout splitv"
                | "focus"
                | "fullscreen enable"
                | "fullscreen disable"
        ) || action
            .strip_prefix("swap container with con_id ")
            .and_then(|s| s.parse::<u64>().ok())
            .is_some_and(|other| allowed_ids.contains(&other))
            || action
                .strip_prefix("resize set width ")
                .or_else(|| action.strip_prefix("resize set height "))
                .and_then(|s| s.strip_suffix(" px"))
                .and_then(|s| s.parse::<u32>().ok())
                .is_some();
        assert!(valid_action, "unexpected sway action: {cmd}");
    }

    #[test]
    fn arrange_presets_on_both_axes_use_verified_numeric_ids_only() {
        let mut tree = FakeTree::new(960, 560);
        for orientation in [Orientation::Horizontal, Orientation::Vertical] {
            for ratio in [500, 600, 700] {
                let mut pair = Pair::new(DeskView::Write, DeskView::Read);
                pair.orientation = orientation;
                pair.ratio = ratio;
                pair.book = Some("a".repeat(64));
                let (result, commands, next_tree) = run_arrange(tree, Arrange::Pair(pair, None));
                let tiles = result.unwrap().unwrap();
                for cmd in &commands {
                    assert_numeric_id_only(cmd, &[101, 202]);
                }
                if orientation == Orientation::Horizontal {
                    assert_eq!(tiles.slots[0].width, 960 * u32::from(ratio) / 1000);
                    assert_eq!(tiles.slots[1].width, 960 - tiles.slots[0].width);
                } else {
                    assert_eq!(tiles.slots[0].height, 560 * u32::from(ratio) / 1000);
                    assert_eq!(tiles.slots[1].height, 560 - tiles.slots[0].height);
                }
                assert_eq!(tiles.focus, 0);
                tree = next_tree;
            }
        }
    }

    #[test]
    fn arrange_swaps_misordered_containers_and_tracks_focus_slot_by_id() {
        let mut tree = FakeTree::new(960, 560);
        tree.nodes.swap(0, 1);
        tree.relayout_equal();

        let mut pair = Pair::new(DeskView::Read, DeskView::Write);
        pair.ratio = 600;
        pair.focus = DeskView::Write;

        let (result, commands, _) = run_arrange(tree, Arrange::Pair(pair, None));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.focus, 1);
        assert_eq!(tiles.slots[0].width, 576);
        assert_eq!(
            commands,
            vec![
                "[con_id=101] swap container with con_id 202",
                "[con_id=101] resize set width 576 px",
                "[con_id=202] focus",
            ]
        );
        for cmd in &commands {
            assert_numeric_id_only(cmd, &[101, 202]);
        }
    }

    #[test]
    fn arrange_focus_mode_and_solo_use_numeric_ids_without_layout_changes() {
        let tree = FakeTree::new(960, 560);
        let mut pair = Pair::new(DeskView::Write, DeskView::Read);
        pair.ratio = 600;
        pair.focus = DeskView::Read;

        // Entering focus mode on slot 1 fullscreens companion (202) and focuses it.
        let (result, commands, tree) = run_arrange(tree, Arrange::Pair(pair.clone(), Some(1)));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.focus, 1);
        assert_eq!(
            commands,
            vec![
                "[con_id=101] fullscreen disable",
                "[con_id=202] fullscreen enable",
                "[con_id=202] focus",
            ]
        );
        for cmd in &commands {
            assert_numeric_id_only(cmd, &[101, 202]);
        }

        // Exiting focus mode disables fullscreen on 202 and restores the split.
        let (result, commands, tree) = run_arrange(tree, Arrange::Pair(pair, None));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.focus, 1);
        assert!(commands.contains(&"[con_id=202] fullscreen disable".to_string()));
        for cmd in &commands {
            assert_numeric_id_only(cmd, &[101, 202]);
        }

        // Switching to solo fullscreens primary (101) only and returns Ok(None).
        let (result, commands, _) = run_arrange(tree, Arrange::Solo);
        assert!(result.unwrap().is_none());
        assert_eq!(commands, vec!["[con_id=101] fullscreen enable"]);
        assert_numeric_id_only(&commands[0], &[101, 202]);
    }

    #[test]
    fn arrange_suspends_on_narrow_output_and_resumes_when_widened() {
        let mut pair = Pair::new(DeskView::Write, DeskView::Read);
        pair.ratio = 700;

        let narrow = FakeTree::new(500, 560);
        let (result, commands, _) = run_arrange(narrow, Arrange::Pair(pair.clone(), None));
        assert!(result.unwrap().is_none());
        assert!(commands.is_empty());

        let wide = FakeTree::new(1000, 560);
        let (result, commands, _) = run_arrange(wide, Arrange::Pair(pair, None));
        let tiles = result.unwrap().unwrap();
        assert_eq!(tiles.slots[0].width, 700);
        assert_eq!(tiles.slots[1].width, 300);
        assert!(commands.contains(&"[con_id=101] resize set width 700 px".to_string()));
        for cmd in &commands {
            assert_numeric_id_only(cmd, &[101, 202]);
        }
    }

    #[test]
    fn arrange_rejects_foreign_pid_extra_sibling_and_failed_verification() {
        let pair = Pair::new(DeskView::Write, DeskView::Read);

        // Foreign PID on companion container is refused.
        let mut foreign = FakeTree::new(960, 560);
        foreign.nodes[1].pid = std::process::id().wrapping_add(1);
        let (result, commands, _) = run_arrange(foreign, Arrange::Pair(pair.clone(), None));
        assert!(result.is_err());
        assert!(commands.is_empty());

        // Extra third sibling means primary and companion are not an exclusive pair.
        let mut extra = FakeTree::new(960, 560);
        extra.nodes.push(FakeNode {
            id: 303,
            pid: 99999,
            app_id: "other.app".into(),
            name: "Other".into(),
            focused: false,
            fullscreen_mode: 0,
            rect: Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 560,
            },
        });
        let (result, commands, _) = run_arrange(extra, Arrange::Pair(pair.clone(), None));
        assert!(result.is_err());
        assert!(commands.is_empty());

        // Sway returning success=false fails the transaction.
        let mut failed_cmd = FakeTree::new(960, 560);
        failed_cmd.fail_commands = true;
        let (result, _, _) = run_arrange(failed_cmd, Arrange::Pair(pair.clone(), None));
        assert!(result.is_err());

        // Post-command tree with wrong focus fails verification.
        let mut wrong_focus = FakeTree::new(960, 560);
        wrong_focus.ignore_focus = true;
        let mut focus_second = pair;
        focus_second.focus = DeskView::Read;
        let (result, _, _) = run_arrange(wrong_focus, Arrange::Pair(focus_second, None));
        assert!(result.is_err());
    }
}
