//! The real app in a pseudo-terminal (#13). vt100 reads what it draws, taria's
//! socket lets the test choose controls by name, and insta keeps snapshots
//! of the screens. Build with `--features test-driver`; see docs/TESTING.md.
#![cfg(test)]
#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(all(target_os = "linux", feature = "pty-qa"))]
#[path = "support/program.rs"]
mod program;

const BINARY: &str = env!("CARGO_BIN_EXE_grimoire");
const WAIT: Duration = Duration::from_secs(15);
/// Held while a terminal opens and while an app starts, so that no app starts with another's terminal.
#[cfg(not(target_os = "linux"))]
static STARTING: Mutex<()> = Mutex::new(());

/// A temporary home with the tutorial's demo book in it.
struct Home {
    dir: PathBuf,
}

impl Home {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("wros-driven-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home")).unwrap();
        // taria only binds its socket in a folder no one else can open.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let made = Command::new(BINARY)
            .args(["wros", "tutorial-demo"])
            .arg(dir.join("book"))
            .envs(Self::env(&dir))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        Self { dir }
    }

    fn env(dir: &Path) -> Vec<(&'static str, PathBuf)> {
        let home = dir.join("home");
        vec![
            ("XDG_CACHE_HOME", home.join("cache")),
            ("XDG_DATA_HOME", home.join("data")),
            ("XDG_CONFIG_HOME", home.join("config")),
            ("HOME", home),
        ]
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The app running in a pseudo-terminal of `width` × `height`.
struct App {
    child: Child,
    master: Arc<OwnedFd>,
    /// Reads what the app draws until told to stop.
    reader: Option<std::thread::JoinHandle<()>>,
    closing: Arc<AtomicBool>,
    screen: Arc<Mutex<vt100::Parser>>,
    driver: Driver,
}

impl App {
    fn start(home: &Home, width: u16, height: u16) -> Self {
        Self::start_with(home, width, height, |_| {})
    }

    fn start_with(
        home: &Home,
        width: u16,
        height: u16,
        configure: impl FnOnce(&mut Command),
    ) -> Self {
        let size = libc::winsize {
            ws_row: height,
            ws_col: width,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // Other tests can start programs at any point, including while we open the
        // terminal. Set close-on-exec as each end opens so none can hold it open.
        #[cfg(target_os = "linux")]
        let (master, slave) = unsafe {
            let flags = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
            let fd = libc::posix_openpt(flags);
            assert!(fd >= 0, "posix_openpt: {}", std::io::Error::last_os_error());
            let master = OwnedFd::from_raw_fd(fd);
            assert_eq!(libc::grantpt(fd), 0);
            assert_eq!(libc::unlockpt(fd), 0);
            let peer = libc::ioctl(fd, libc::TIOCGPTPEER, flags);
            assert!(
                peer >= 0,
                "TIOCGPTPEER: {}",
                std::io::Error::last_os_error()
            );
            let slave = OwnedFd::from_raw_fd(peer);
            assert_eq!(libc::ioctl(peer, libc::TIOCSWINSZ, &size), 0);
            (master, slave)
        };
        #[cfg(not(target_os = "linux"))]
        let (master, slave) = {
            let (mut master, mut slave) = (0, 0);
            let opening = STARTING
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let opened = unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    &size,
                )
            };
            assert_eq!(opened, 0, "openpty");
            // The app must not hold the other end of its own terminal, or closing it here does nothing.
            assert_eq!(
                unsafe { libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC) },
                0
            );
            drop(opening);
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) }
        };
        let socket = home.dir.join("driver.sock");
        let mut command = Command::new(BINARY);
        command
            .arg(home.dir.join("book"))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TERM", "xterm-256color")
            .env("LANG", "C.UTF-8")
            .env("WROS_TEST_DRIVER_SOCKET", &socket)
            .envs(Home::env(&home.dir))
            .current_dir(home.dir.join("home"))
            .stdin(Stdio::from(slave.try_clone().unwrap()))
            .stdout(Stdio::from(slave.try_clone().unwrap()))
            .stderr(Stdio::from(slave));
        configure(&mut command);
        unsafe {
            command.pre_exec(|| {
                // Its own session, with the pseudo-terminal as its terminal.
                if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = {
            #[cfg(not(target_os = "linux"))]
            let _starting = STARTING
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            command.spawn().unwrap()
        };
        let master = Arc::new(master);
        let rows_cols = (
            std::num::NonZero::new(height).unwrap(),
            std::num::NonZero::new(width).unwrap(),
        );
        let screen = Arc::new(Mutex::new(vt100::Parser::new(rows_cols.0, rows_cols.1, 0)));
        let closing = Arc::new(AtomicBool::new(false));
        let reader = {
            let (master, screen) = (Arc::clone(&master), Arc::clone(&screen));
            let closing = Arc::clone(&closing);
            std::thread::spawn(move || {
                let mut buffer = [0u8; 65536];
                let mut tail = Vec::new();
                while !closing.load(Ordering::SeqCst) {
                    let mut ready = libc::pollfd {
                        fd: master.as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    if unsafe { libc::poll(&mut ready, 1, 50) } == 0 {
                        continue;
                    }
                    let read = unsafe {
                        libc::read(master.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len())
                    };
                    if read <= 0 {
                        break;
                    }
                    let chunk = &buffer[..read as usize];
                    // The app asks where the cursor is at start; answer as a terminal would.
                    tail.extend_from_slice(chunk);
                    let asks = tail.windows(4).filter(|w| w == b"\x1b[6n").count();
                    for _ in 0..asks {
                        let reply = b"\x1b[1;1R";
                        unsafe {
                            libc::write(master.as_raw_fd(), reply.as_ptr().cast(), reply.len())
                        };
                    }
                    let keep = tail.len().saturating_sub(3);
                    tail.drain(..keep);
                    screen.lock().unwrap().process(chunk);
                }
            })
        };
        let driver = Driver::connect(&socket);
        let app = Self {
            child,
            master,
            reader: Some(reader),
            closing,
            screen,
            driver,
        };
        app.until("the book and its first tree", |s, t| {
            (s.contains("Brass Key") || s.contains("WrOS"))
                && node(t, &|n| n["id"] == "system-busy").is_some()
        });
        app
    }

    fn screen(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    fn send(&self, bytes: &[u8]) {
        let written =
            unsafe { libc::write(self.master.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) };
        assert_eq!(written, bytes.len() as isize);
    }

    /// Waits until `ready` holds for the screen and the latest published tree.
    fn until(&self, what: &str, ready: impl Fn(&str, &serde_json::Value) -> bool) {
        let end = Instant::now() + WAIT;
        loop {
            let (screen, tree) = (self.screen(), self.driver.tree());
            if ready(&screen, &tree) {
                return;
            }
            assert!(
                Instant::now() < end,
                "waited for {what}\n{screen}\n{tree:#}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Chooses the row labelled `label` on the open page or menu.
    fn choose(&mut self, label: &str) {
        self.until(label, |_, tree| row(tree, label).is_some());
        let id = row(&self.driver.tree(), label).unwrap();
        self.driver.act(&id);
    }

    fn activate(&mut self, id: &str) {
        self.until(id, |_, tree| node(tree, &|n| n["id"] == id).is_some());
        self.driver.act(id);
    }

    /// Closes the terminal window, as far as the app can tell.
    fn close_terminal(&mut self) {
        self.closing.store(true, Ordering::SeqCst);
        self.reader.take().unwrap().join().unwrap();
        let nothing = std::fs::File::open("/dev/null").unwrap();
        // The last copy of the master goes here, and the kernel hangs up.
        drop(std::mem::replace(
            &mut self.master,
            Arc::new(nothing.into()),
        ));
    }

    fn signal(&self, signal: i32) {
        assert_eq!(unsafe { libc::kill(self.child.id() as i32, signal) }, 0);
    }

    fn exit(&mut self) -> std::process::ExitStatus {
        wait_for("the app to leave", || self.child.try_wait().unwrap())
    }

    /// The Settings box under `title`, once all of it is drawn and it no longer changes. A frame
    /// goes to the terminal and the tree to a socket, so either can be here first.
    fn settings_box(&self, title: &str) -> String {
        let end = Instant::now() + WAIT;
        let mut last = String::new();
        loop {
            let now = settings_box(&self.screen());
            let whole = now.starts_with(&format!("┌ {title} ─"))
                && now.lines().last().is_some_and(|row| row.starts_with('└'));
            if whole && now == last {
                return now;
            }
            assert!(Instant::now() < end, "waited for {title}\n{now}");
            last = now;
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The test's side of the taria socket: the newest tree the app published, and inputs.
struct Driver {
    writer: UnixStream,
    tree: Arc<Mutex<serde_json::Value>>,
    next: u64,
}

impl Driver {
    fn connect(path: &Path) -> Self {
        let end = Instant::now() + WAIT;
        let stream = loop {
            match UnixStream::connect(path) {
                Ok(stream) => break stream,
                Err(_) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
                Err(error) => panic!("the test driver socket never opened: {error}"),
            }
        };
        let tree = Arc::new(Mutex::new(serde_json::Value::Null));
        let hello = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        {
            let (reader, tree, hello) = (
                stream.try_clone().unwrap(),
                Arc::clone(&tree),
                Arc::clone(&hello),
            );
            std::thread::spawn(move || {
                for line in BufReader::new(reader).lines().map_while(Result::ok) {
                    let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else {
                        continue;
                    };
                    match message["type"].as_str() {
                        Some("hello") => {
                            *hello.0.lock().unwrap() = true;
                            hello.1.notify_all();
                        }
                        Some("snapshot") => *tree.lock().unwrap() = message,
                        _ => {}
                    }
                }
            });
        }
        // Input written before the app's hello is thrown away.
        let (said, wake) = &*hello;
        let said = wake
            .wait_timeout_while(said.lock().unwrap(), WAIT, |said| !*said)
            .unwrap();
        assert!(*said.0, "no hello from the app");
        Self {
            writer: stream,
            tree,
            next: 1,
        }
    }

    fn tree(&self) -> serde_json::Value {
        self.tree.lock().unwrap().clone()
    }

    fn act(&mut self, node: &str) {
        self.send_input(serde_json::json!({"kind": "act", "node": node, "action": "activate"}));
    }

    fn send_input(&mut self, input: serde_json::Value) -> u64 {
        let id = self.next;
        self.next += 1;
        writeln!(
            self.writer,
            "{}",
            serde_json::json!({"type":"input", "id":id, "input":input})
        )
        .unwrap();
        id
    }

    #[cfg(target_os = "linux")]
    fn input(&mut self, input: serde_json::Value) {
        let id = self.send_input(input);
        let end = Instant::now() + WAIT;
        while Instant::now() < end {
            if self.tree()["after_input"] == id {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the window did not acknowledge input {id}: {}", self.tree());
    }
}

/// The open page's title in `tree`.
fn title(tree: &serde_json::Value) -> String {
    node(tree, &|n| n["id"] == "page")
        .and_then(|page| page["label"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The first node in `tree` that `wanted` accepts.
fn node<'t>(
    tree: &'t serde_json::Value,
    wanted: &dyn Fn(&serde_json::Value) -> bool,
) -> Option<&'t serde_json::Value> {
    if wanted(tree) {
        return Some(tree);
    }
    match tree {
        serde_json::Value::Array(items) => items.iter().find_map(|item| node(item, wanted)),
        serde_json::Value::Object(fields) => fields.values().find_map(|value| node(value, wanted)),
        _ => None,
    }
}

/// The id of the choosable row whose label starts with `label`.
fn row(tree: &serde_json::Value, label: &str) -> Option<String> {
    node(tree, &|n| {
        n["role"] == "list_item"
            && n["label"].as_str().is_some_and(|l| l.starts_with(label))
            && n["actions"].as_array().is_some_and(|a| !a.is_empty())
    })
    .and_then(|n| n["id"].as_str().map(str::to_string))
}

/// The screen as text, trimmed on the right, for a snapshot.
fn plain(screen: &str) -> String {
    screen
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn menu_and_dialog_actions_use_labels_without_publishing_the_draft_name() {
    let home = Home::new("menu-dialog");
    let mut app = App::start(&home, 100, 30);
    // rc13: the menu bar, lit on File with its menu down.
    app.activate("open-menu");
    app.until("file menu", |s, t| {
        s.contains("File") && s.contains("Help") && node(t, &|n| n["id"] == "menu-file").is_some()
    });
    app.choose("New project…");
    app.until("new project dialog", |s, t| {
        s.contains("NEW PROJECT")
            && node(t, &|n| {
                n["role"] == "dialog" && n["label"] == "New project…"
            })
            .is_some()
    });
    app.send(b"Private draft title");
    app.until("typed title", |s, _| s.contains("Private draft title"));
    assert!(
        !app.driver
            .tree()
            .to_string()
            .contains("Private draft title")
    );
    app.activate("dialog-new-book-cancel");
    app.until("cancelled dialog", |s, t| {
        !s.contains("NEW PROJECT") && node(t, &|n| n["role"] == "dialog").is_none()
    });
    assert!(!home.dir.join("Private draft title").exists());
}

#[cfg(all(target_os = "linux", feature = "pty-qa"))]
#[test]
fn lock_handoff_has_a_public_status_and_discards_queued_driver_actions() {
    let home = Home::new("lock-driver");
    let locker = home.dir.join("locker");
    program::write(
        &locker,
        r#"#!/bin/sh
exec timeout --foreground 20 sh -c '
    printf "QA locker is waiting\r\n"
    IFS= read -r gate
    test "$gate" = release
'
"#,
    );
    let mut app = App::start_with(&home, 100, 30, |command| {
        command.env("WROS_QA_LOCK_HELPER", &locker);
    });
    app.activate("open-settings");
    for label in ["System", "Battery and power", "Lock writing session"] {
        app.choose(label);
    }
    app.until("independent locker and public lock status", |s, t| {
        s.contains("QA locker is waiting") && node(t, &|n| n["id"] == "lock-handoff").is_some()
    });
    let tree = app.driver.tree();
    assert!(
        node(&tree, &|n| n["actions"]
            .as_array()
            .is_some_and(|a| !a.is_empty()))
        .is_none()
    );
    assert!(node(&tree, &|n| n["id"] == "page" || n["id"] == "status").is_none());
    app.driver.act("open-settings");
    app.driver
        .send_input(serde_json::json!({"kind": "text", "text": "queued-during-lock"}));
    app.send(b"release\n");
    app.until("writing display restored", |s, _| {
        s.contains("Battery and power")
    });
    app.driver = Driver::connect(&home.dir.join("driver.sock"));
    app.until("same page on the fresh driver connection", |_, t| {
        row(t, "Lock writing session").is_some()
            && node(t, &|n| n["value"] == "Writing session unlocked.").is_some()
    });
    assert!(!app.screen().contains("queued-during-lock"));
    app.choose("Lock writing session");
    app.until("second lock through the fresh connection", |s, t| {
        s.contains("QA locker is waiting") && node(t, &|n| n["id"] == "lock-handoff").is_some()
    });
    app.send(b"release\n");
    app.until("writing display restored again", |s, _| {
        s.contains("Battery and power")
    });
}

#[cfg(target_os = "linux")]
#[test]
fn failed_wifi_scan_shows_the_writer_how_to_retry() {
    use grimoire_core::project::{Kind, Project};

    let home = Home::new("wifi-scan");
    let book = Project::load(&home.dir.join("book")).unwrap();
    let scene = &book
        .nodes
        .iter()
        .find(|n| n.in_manuscript && n.kind == Kind::Scene)
        .unwrap()
        .path;
    let before = std::fs::read(scene).unwrap();
    let mut app = App::start_with(&home, 100, 30, |command| {
        command.env(
            "DBUS_SYSTEM_BUS_ADDRESS",
            format!("unix:path={}/missing-bus", home.dir.display()),
        );
    });
    app.activate("open-settings");
    for label in ["System", "Wi-Fi and networking"] {
        app.choose(label);
    }
    app.until("the Wi-Fi page and an idle system service", |_, t| {
        row(t, "Scan Wi-Fi networks").is_some()
            && node(t, &|n| n["id"] == "system-busy").is_some_and(|n| n["value"] == "false")
    });
    app.choose("Scan Wi-Fi networks");
    app.until("the failed scan and retry instructions", |s, t| {
        s.contains("Couldn't scan for Wi-Fi")
            && s.contains("Make sure Wi-Fi is on")
            && row(t, "Refresh scan").is_some()
    });
    assert!(!app.screen().contains("nmcli"));
    assert_eq!(std::fs::read(scene).unwrap(), before);
}

/// rc13: just the Settings box, which sits over the page under the menu bar
/// (the page beside it carries a clock and an animation).
fn settings_box(screen: &str) -> String {
    let rows: Vec<&str> = screen.lines().collect();
    let Some((top, left)) = rows.iter().enumerate().find_map(|(i, row)| {
        row.find("┌ WrOS · Settings")
            .map(|at| (i, row[..at].chars().count()))
    }) else {
        return plain(screen);
    };
    let width = rows[top]
        .chars()
        .skip(left)
        .position(|c| c == '┐')
        .map_or(0, |at| at + 1);
    let mut out = vec![];
    for row in &rows[top..] {
        let cut: String = row.chars().skip(left).take(width).collect();
        let bottom = cut.starts_with('└');
        out.push(cut.trim_end().to_string());
        if bottom {
            break;
        }
    }
    out.join("\n")
}

fn recovery_has_answer(screen: &str) -> bool {
    screen.contains("Unavailable: ") || screen.contains("Root filesystem: ")
}

#[test]
fn the_recovery_wait_accepts_a_helper_that_exits_with_an_error() {
    assert!(!recovery_has_answer("Recovery status was not read"));
    assert!(recovery_has_answer("Root filesystem: btrfs"));
    assert!(recovery_has_answer("Unavailable: starting wros-update"));
    assert!(recovery_has_answer(
        "Recovery status was not read\nUnavailable: wros-update: status request failed"
    ));
}

#[test]
fn settings_pages_are_reached_by_name_and_drawn_as_their_snapshots() {
    let home = Home::new("settings");
    let mut app = App::start(&home, 100, 30);
    app.activate("open-settings");
    app.until("Settings", |_, tree| {
        node(tree, &|n| n["id"] == "page").is_some()
    });
    insta::assert_snapshot!("settings_top", app.settings_box("WrOS · Settings"));

    for (group, page) in [
        ("Backups and accounts", "Google Drive"),
        ("Updates and recovery", "Recovery"),
    ] {
        app.choose(group);
        let opened = format!("Settings › {group}");
        app.until(&opened, |s, _| s.contains(&opened));
        app.choose(page);
        let want = format!("Settings › {group} › {page}");
        app.until(&want, |s, t| s.contains(&want) && title(t).contains(&want));
        app.send(b"\x1b");
        app.until("back in the group", |s, _| !s.contains(&want));
        app.send(b"\x1b");
        app.until("back at the top", |_, tree| {
            node(tree, &|n| n["id"] == "page")
                .is_some_and(|p| p["label"].as_str().is_some_and(|l| !l.contains('›')))
        });
    }
    app.choose("Updates and recovery");
    // The status comes from a program of its own, which not every machine that runs this test has.
    app.until("the answer about recovery", |s, _| recovery_has_answer(s));
    let page = app.settings_box("WrOS · Settings › Updates and recovery");
    let mut rows: Vec<String> = page.lines().map(String::from).collect();
    let last = rows.len() - 2;
    for row in &mut rows[3..last] {
        let inside = row.chars().count() - 2;
        *row = format!("│{}│", " ".repeat(inside));
    }
    insta::assert_snapshot!("updates_and_recovery", rows.join("\n"));
}

#[test]
fn a_narrow_console_lists_every_system_page() {
    let home = Home::new("narrow");
    let mut app = App::start(&home, 80, 24);
    assert!(app.driver.tree().to_string().contains("system-busy"));
    app.activate("open-settings");
    app.choose("System");
    app.until("System", |s, _| s.contains("Settings › System"));
    for page in [
        "Wi-Fi and networking",
        "Display",
        "Battery and power",
        "Date and time",
    ] {
        app.until(page, |_, tree| row(tree, page).is_some());
    }
    assert!(app.screen().contains("Battery and power"));
}

#[test]
fn typed_words_reach_the_book_and_the_published_tree_carries_no_prose() {
    let home = Home::new("typing");
    let app = App::start(&home, 100, 30);
    // Ctrl-K finds the scene, as a person would.
    app.send(b"\x0bThe Brass Key\r");
    app.until("the scene", |s, _| s.contains("Brass Key"));
    app.send(b"Typed through the terminal. ");
    app.until("typed words", |s, _| {
        s.contains("Typed through the terminal.")
    });
    let tree = app.driver.tree().to_string();
    assert!(!tree.contains("Typed through the terminal"), "{tree}");
}

fn wait_for<T>(what: &str, mut found: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + WAIT;
    loop {
        if let Some(found) = found() {
            return found;
        }
        assert!(Instant::now() < end, "waited for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

const LAST_WORDS: &str = "Typed before the window closed. ";

/// A book that syncs to a stand-in Drive, open with words typed after the running pass read it.
/// That pass ends, and the next can start, once `hold` is gone.
fn typed_during_a_sync(tag: &str) -> (Home, App) {
    let home = Home::new(tag);
    let helper = home.dir.join("wros-sync");
    std::fs::write(
        &helper,
        r#"import json, sys, time
from pathlib import Path

here = Path(__file__).parent
book = Path(json.load(sys.stdin)['project'])
words = ''.join(p.read_text() for p in sorted(book.rglob('*.md')) if '.grimoire' not in p.parts)
(here / 'scanned').touch()
while (here / 'hold').exists():
    time.sleep(0.02)
(here / 'drive').write_text(words)
print('{"ok":true,"data":{"status":"synced","uploaded":1}}')
"#,
    )
    .unwrap();
    std::fs::write(home.dir.join("hold"), "").unwrap();
    std::fs::create_dir_all(home.dir.join("book/.grimoire")).unwrap();
    std::fs::write(home.dir.join("book/.grimoire/sync.json"), "{}").unwrap();
    let app = App::start_with(&home, 100, 30, |command| {
        command.env("WROS_TEST_SYNC_HELPER", &helper);
    });
    wait_for("the first sync", || {
        home.dir.join("scanned").exists().then_some(())
    });
    app.send(b"\x0bThe Brass Key\r");
    app.until("the scene", |s, _| s.contains("Brass Key"));
    app.send(LAST_WORDS.as_bytes());
    app.until("typed words", |s, _| s.contains(LAST_WORDS.trim()));
    (home, app)
}

fn saved(folder: &Path) -> bool {
    std::fs::read_dir(folder).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            return path.file_name().unwrap() != ".grimoire" && saved(&path);
        }
        std::fs::read_to_string(path).is_ok_and(|text| text.contains(LAST_WORDS.trim()))
    })
}

#[test]
fn closing_the_terminal_window_finishes_the_last_drive_sync() {
    let (home, mut app) = typed_during_a_sync("closed-window");
    app.close_terminal();
    let book = home.dir.join("book");
    wait_for("the words on this computer", || saved(&book).then_some(()));
    std::fs::remove_file(home.dir.join("hold")).unwrap();
    let left = app.exit();
    assert!(left.success(), "{left}");
    let drive = std::fs::read_to_string(home.dir.join("drive")).unwrap();
    assert!(drive.contains(LAST_WORDS.trim()), "Drive has the words too");
}

/// With a box open there's no cursor to give back, and nowhere left to say so.
#[test]
fn closing_the_terminal_window_with_a_box_open_finishes_the_last_drive_sync() {
    let (home, mut app) = typed_during_a_sync("closed-window-box");
    app.activate("open-settings");
    app.choose("System");
    app.until("System", |s, _| s.contains("Settings › System"));
    app.close_terminal();
    let book = home.dir.join("book");
    wait_for("the words on this computer", || saved(&book).then_some(()));
    std::fs::remove_file(home.dir.join("hold")).unwrap();
    let left = app.exit();
    assert!(left.success(), "{left}");
    let drive = std::fs::read_to_string(home.dir.join("drive")).unwrap();
    assert!(drive.contains(LAST_WORDS.trim()), "Drive has the words too");
}

#[test]
fn being_told_to_stop_leaves_the_last_sync_for_the_next_start() {
    for window_closed_first in [false, true] {
        let (home, mut app) = typed_during_a_sync("told-to-stop");
        let book = home.dir.join("book");
        if window_closed_first {
            app.close_terminal();
            wait_for("the words on this computer", || saved(&book).then_some(()));
            std::thread::sleep(Duration::from_millis(500));
            assert!(app.child.try_wait().unwrap().is_none(), "it left mid-sync");
        }
        app.signal(libc::SIGTERM);
        let left = app.exit();
        assert!(
            left.success(),
            "{left}, window closed first: {window_closed_first}"
        );
        assert!(saved(&book));
        assert!(
            !home.dir.join("drive").exists(),
            "nothing waited for the sync"
        );
    }
}

#[test]
fn outline_today_saves_and_reopens_through_the_terminal() {
    let home = Home::new("outline-today");
    let open_outline = |app: &App| {
        app.send(b"\x0bOutline\r");
        app.until("Outline Today", |screen, _| {
            screen.contains("Outline · Today")
        });
    };
    let app = App::start(&home, 80, 24);
    open_outline(&app);
    app.send(b"nNote from the terminal\r");
    app.until("the saved note", |screen, _| {
        screen.contains("• Note from the terminal")
    });
    drop(app);

    let app = App::start(&home, 80, 24);
    open_outline(&app);
    app.until("the reopened note", |screen, _| {
        screen.contains("• Note from the terminal")
    });
}

#[cfg(target_os = "linux")]
#[test]
fn the_wayland_window_draws_and_saves_unicode_without_a_terminal_reader() {
    let home = Home::new("wayland");
    let runtime = home.dir.join("run");
    std::fs::create_dir(&runtime).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = home.dir.join("window.sock");
    let ready = home.dir.join("ready");
    let log = home.dir.join("window.log");
    // WROS_TEST_SWAY names a packaged sway (Nix); the GL loader settings a Nix build sets pass through.
    let sway = std::env::var_os("WROS_TEST_SWAY").unwrap_or_else(|| "sway".into());
    let config = home.dir.join("sway.conf");
    std::fs::write(
        &config,
        format!(
            "xwayland disable\ninput type:keyboard xkb_layout us\ninput type:keyboard xkb_variant colemak\nexec {BINARY:?} {:?}\n",
            home.dir.join("book")
        ),
    )
    .unwrap();
    let passed: Vec<(&str, std::ffi::OsString)> = [
        "LD_LIBRARY_PATH",
        "LIBGL_DRIVERS_PATH",
        "__EGL_VENDOR_LIBRARY_DIRS",
    ]
    .into_iter()
    .filter_map(|name| std::env::var_os(name).map(|value| (name, value)))
    .collect();
    let child = Command::new(sway)
        .args(["--unsupported-gpu", "--config"])
        .arg(config)
        .env_clear()
        .envs(Home::env(&home.dir))
        .envs(passed)
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "C.UTF-8")
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("WLR_BACKENDS", "headless")
        .env("WLR_RENDERER", "pixman")
        .env("LIBGL_ALWAYS_SOFTWARE", "1")
        .env("WLR_LIBINPUT_NO_DEVICES", "1")
        .env("XKB_DEFAULT_LAYOUT", "us")
        .env("XKB_DEFAULT_VARIANT", "colemak")
        .env("WROS_SESSION", "wayland")
        .env("WROS_READY_FILE", &ready)
        .env("WROS_TEST_DRIVER_SOCKET", &socket)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log).unwrap())
        .process_group(0)
        .spawn()
        .unwrap();
    struct Running(Child, PathBuf);
    impl Drop for Running {
        fn drop(&mut self) {
            if std::thread::panicking() {
                eprintln!(
                    "window log: {}",
                    std::fs::read_to_string(&self.1).unwrap_or_default()
                );
            }
            // Sway and its writing client share this fixture's private process group.
            unsafe { libc::killpg(self.0.id() as libc::pid_t, libc::SIGKILL) };
            let _ = self.0.wait();
        }
    }
    let mut running = Running(child, log.clone());
    let deadline = Instant::now() + Duration::from_secs(45);
    while !ready.exists() {
        assert!(
            Instant::now() < deadline && running.0.try_wait().unwrap().is_none(),
            "no first frame: {}",
            std::fs::read_to_string(&log).unwrap()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut driver = Driver::connect(&socket);
    driver.input(serde_json::json!({"kind":"key", "key":"ctrl+k"}));
    driver.input(serde_json::json!({"kind":"text", "text":"The Brass Key"}));
    driver.input(serde_json::json!({"kind":"key", "key":"enter"}));
    driver.input(serde_json::json!({"kind":"text", "text":"Window Café Ω. "}));
    driver.input(serde_json::json!({"kind":"key", "key":"ctrl+s"}));

    // These keys go through sway, XKB and the Wayland client, rather than the private driver.
    // Physical C ; U K M A N spells "colemak"; right Alt, apostrophe, K composes é.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let protocol = root.join("os/tests/protocols/virtual-keyboard-unstable-v1.xml");
    for (mode, file) in [
        ("client-header", "virtual-keyboard.h"),
        ("private-code", "virtual-keyboard.c"),
    ] {
        assert!(
            Command::new("wayland-scanner")
                .arg(mode)
                .arg(&protocol)
                .arg(home.dir.join(file))
                .status()
                .unwrap()
                .success()
        );
    }
    let helper = home.dir.join("wayland-keys");
    assert!(
        Command::new("cc")
            .args(["-Wall", "-Wextra", "-Werror", "-I"])
            .arg(&home.dir)
            .arg(root.join("os/tests/wayland-keys.c"))
            .arg(home.dir.join("virtual-keyboard.c"))
            .args(["-lwayland-client", "-lxkbcommon", "-o"])
            .arg(&helper)
            .status()
            .unwrap()
            .success()
    );
    let wayland = std::fs::read_dir(&runtime)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.file_name())
        .find(|n| {
            n.to_str()
                .is_some_and(|n| n.starts_with("wayland-") && !n.ends_with(".lock"))
        })
        .expect("sway's socket");
    let mut keys = Command::new(helper)
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("WAYLAND_DISPLAY", wayland)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut replies = BufReader::new(keys.stdout.take().unwrap());
    let mut reply = String::new();
    replies.read_line(&mut reply).unwrap();
    assert_eq!(reply, "ready\n");
    for (code, control) in [
        (46, 0),
        (39, 0),
        (22, 0),
        (37, 0),
        (50, 0),
        (30, 0),
        (49, 0),
        (57, 0),
        (100, 0),
        (40, 0),
        (37, 0),
        (57, 0),
        (32, 1),
    ] {
        writeln!(keys.stdin.as_mut().unwrap(), "{code} {control}").unwrap();
        reply.clear();
        replies.read_line(&mut reply).unwrap();
        assert_eq!(reply, "sent\n");
        std::thread::sleep(Duration::from_millis(30));
    }
    drop(keys.stdin.take());
    assert!(keys.wait().unwrap().success());
    const ALL: &str = "Window Café Ω. colemak é ";
    /// The saved scene, from the words the driver typed. The history has an
    /// earlier copy of it that says less.
    fn typed(dir: &Path) -> Option<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                if path.is_dir() {
                    return typed(&path);
                }
                let text = path
                    .extension()
                    .is_some_and(|e| e == "md")
                    .then(|| std::fs::read_to_string(path).unwrap())?;
                let start = text.find("Window Café Ω. ")?;
                Some(text[start..].chars().take(40).collect::<String>())
            })
            .max_by_key(|t| t.starts_with(ALL))
    }
    let deadline = Instant::now() + WAIT;
    loop {
        let typed = typed(&home.dir.join("book"));
        if typed
            .as_ref()
            .is_some_and(|t| t.starts_with(ALL))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Colemak and compose input did not reach the saved scene: {typed:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!driver.tree().to_string().contains("Window Café Ω"));
    driver.input(serde_json::json!({"kind":"act", "node":"open-settings", "action":"activate"}));
    for label in [
        "System",
        "Display",
        "Night light and automatic brightness",
        "Read saved display settings",
    ] {
        let end = Instant::now() + WAIT;
        let id = loop {
            let tree = driver.tree();
            let busy =
                node(&tree, &|n| n["id"] == "system-busy").is_some_and(|n| n["value"] == "true");
            if !busy && let Some(id) = row(&tree, label) {
                break id;
            }
            assert!(Instant::now() < end, "no {label}: {tree}");
            std::thread::sleep(Duration::from_millis(25));
        };
        driver.input(serde_json::json!({"kind":"act", "node":id, "action":"activate"}));
    }
    // This sway starts only the app. The VM tests run the night light service itself.
    let end = Instant::now() + WAIT;
    while !driver
        .tree()
        .to_string()
        .contains("Unavailable: Night light service is unavailable.")
    {
        assert!(
            Instant::now() < end,
            "missing night light service not shown: {}",
            driver.tree()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!driver.tree().to_string().contains("Window Café Ω"));
}
