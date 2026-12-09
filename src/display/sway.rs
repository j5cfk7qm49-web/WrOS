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
mod tests {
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
}
