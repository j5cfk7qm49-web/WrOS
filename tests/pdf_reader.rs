#![cfg(target_os = "linux")]

#[path = "../src/pdf_reader/mod.rs"]
mod pdf_reader;
#[path = "../src/worker_pipe.rs"]
mod worker_pipe;

use pdf_reader::{Error, Failure, MAX_FILE_BYTES, Reply, Request, Session, Tile};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

static TEST_WORKER: Mutex<()> = Mutex::new(());
const SHORT: Duration = Duration::from_millis(350);
const NORMAL: Duration = Duration::from_secs(5);

const FIXTURE: &str = r#"
import socket, struct, sys, time

mode = sys.argv[1]
sock = socket.socket(fileno=1)
pipe = sock.makefile("rb")

def reply(op, payload):
    sock.sendall(struct.pack("<4I", 2, op, 0, len(payload)) + payload)

pipe.read(8)
if mode == "open-hang":
    time.sleep(30)
reply(0, struct.pack("<I", 1))

while request := pipe.read(36):
    version, op, page, *tile = struct.unpack("<9I", request)
    if mode == "hang":
        time.sleep(30)
    if mode == "exit":
        sock.sendall(b"\x01\x00")
        sys.exit(17)
    if mode == "version":
        sock.sendall(struct.pack("<4I", 1, op, 0, 0))
    elif mode == "oversize":
        sock.sendall(struct.pack("<4I", 2, op, 0, 0xffffffff))
    elif mode == "geometry":
        reply(op, struct.pack("<6f2I", 0, 0, float("nan"), 100, 200, 100, 0, 0))
    elif mode == "page-content":
        reply(op, struct.pack("<6f2I", 0, 0, 200, 100, 100, 200, 1, 4))
    elif mode == "offset":
        glyph = struct.pack("<3I4f", 7, ord("A"), 2, 10, 20, 15, 30)
        reply(op, glyph + glyph)
    elif op == 1:
        reply(op, struct.pack("<6f2I", 0, 0, 200, 100, 100, 200, 1, 3) + b"iv")
    elif op == 2:
        glyph = struct.pack("<3I4f", 7, 2, 2, 10, 20, 15, 30)
        reply(op, glyph + struct.pack("<7I", 8, 10, 1, 0, 0, 0, 0))
    elif op == 3:
        reply(op, bytes([0x14, 0x64, 0xe0, 0xff]) * tile[-2] * tile[-1])
"#;

fn python() -> PathBuf {
    if let Some(path) = std::env::var_os("WROS_TOOLS_PYTHON")
        .or_else(|| option_env!("WROS_TOOLS_PYTHON").map(Into::into))
    {
        return PathBuf::from(path);
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join("python3"))
        .find(|path| path.is_file())
        .expect("Python from the WrOS test environment")
}

fn input() -> File {
    File::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap()
}

fn fixture(mode: &str, timeout: Duration) -> Result<Session, Error> {
    let mut command = Command::new(python());
    command.args(["-I", "-c", FIXTURE, mode]);
    Session::open_with(&input(), &mut command, timeout, || false)
}

fn healthy() {
    let mut session = fixture("ok", NORMAL).unwrap();
    assert_eq!(session.page_count(), 1);
    assert!(matches!(
        session.request(Request::Page(0), || false),
        Ok(Reply::Page(_))
    ));
}

#[test]
fn accepts_page_facts_source_offsets_and_bgra() {
    let _serial = TEST_WORKER.lock().unwrap();
    let mut session = fixture("ok", NORMAL).unwrap();
    assert_eq!(session.page_count(), 1);
    assert!(matches!(fixture("ok", NORMAL), Err(Error::Busy)));
    let Reply::Page(facts) = session.request(Request::Page(0), || false).unwrap() else {
        panic!("missing page facts");
    };
    assert_eq!(
        (facts.width, facts.height, facts.rotation),
        (100.0, 200.0, 1)
    );
    assert_eq!(facts.crop.right, 200.0);
    assert_eq!(facts.label.as_deref(), Some("iv"));
    assert!(facts.images && facts.other_content);
    let Reply::Text(chars) = session.request(Request::Text(0), || false).unwrap() else {
        panic!("missing text");
    };
    assert_eq!((chars[0].offset, chars[0].value), (7, '\u{2}'));
    assert_eq!(chars[0].bounds.unwrap().left, 10.0);
    assert!(!chars[0].generated);
    assert_eq!((chars[1].offset, chars[1].value), (8, '\n'));
    assert!(chars[1].generated && chars[1].bounds.is_none());

    let mut tile = Tile {
        page_width: 100,
        page_height: 200,
        x: 2,
        y: 3,
        width: 1,
        height: 1,
    };
    let Reply::Tile(pixels) = session.request(Request::Tile(0, tile), || false).unwrap() else {
        panic!("missing tile");
    };
    assert_eq!(pixels, [0x14, 0x64, 0xe0, 0xff]);
    tile.x = u32::MAX;
    assert!(matches!(
        session.request(Request::Tile(0, tile), || false),
        Err(Error::Pdf(Failure::Limit))
    ));
    assert!(matches!(
        session.request(Request::Page(1), || false),
        Err(Error::Pdf(Failure::InvalidPage))
    ));
    assert!(session.request(Request::Page(0), || false).is_ok());
}

#[test]
fn rejects_oversized_and_writable_descriptors_before_spawn() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(MAX_FILE_BYTES + 1).unwrap();
    assert!(matches!(
        Session::open(file.as_file(), || false),
        Err(Error::Pdf(Failure::InvalidFile))
    ));
    let read_only = File::open(file.path()).unwrap();
    assert!(matches!(
        Session::open(&read_only, || false),
        Err(Error::Pdf(Failure::Limit))
    ));
}

#[test]
fn bad_lengths_versions_geometry_and_offsets_retire_the_session() {
    let _serial = TEST_WORKER.lock().unwrap();
    for (mode, request) in [
        ("oversize", Request::Text(0)),
        ("version", Request::Page(0)),
        ("geometry", Request::Page(0)),
        ("page-content", Request::Page(0)),
        ("offset", Request::Text(0)),
    ] {
        let mut session = fixture(mode, NORMAL).unwrap();
        assert!(
            matches!(session.request(request, || false), Err(Error::InvalidReply)),
            "{mode}"
        );
        assert!(matches!(
            session.request(Request::Page(0), || false),
            Err(Error::Exited)
        ));
        healthy();
    }
}

#[test]
fn stalled_open_and_stalled_page_have_deadlines() {
    let _serial = TEST_WORKER.lock().unwrap();
    let start = Instant::now();
    assert!(matches!(fixture("open-hang", SHORT), Err(Error::TimedOut)));
    assert!(start.elapsed() < Duration::from_secs(1));
    let mut session = fixture("hang", SHORT).unwrap();
    let start = Instant::now();
    assert!(matches!(
        session.request(Request::Page(0), || false),
        Err(Error::TimedOut)
    ));
    assert!(start.elapsed() < Duration::from_secs(1));
    healthy();
}

#[test]
fn cancelling_an_in_flight_request_allows_an_explicit_reopen() {
    let _serial = TEST_WORKER.lock().unwrap();
    let mut session = fixture("hang", NORMAL).unwrap();
    let start = Instant::now();
    assert!(matches!(
        session.request(Request::Text(0), || start.elapsed()
            > Duration::from_millis(40)),
        Err(Error::Cancelled)
    ));
    assert!(start.elapsed() < Duration::from_secs(1));
    healthy();
}

#[test]
fn partial_reply_followed_by_exit_allows_an_explicit_reopen() {
    let _serial = TEST_WORKER.lock().unwrap();
    let mut session = fixture("exit", NORMAL).unwrap();
    assert!(matches!(
        session.request(Request::Page(0), || false),
        Err(Error::Exited)
    ));
    healthy();
}
