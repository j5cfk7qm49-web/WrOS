//! The real `wros-boot unlock` on a pseudo-terminal standing in for the console:
//! what the boot image's wrapper gets on standard output, and its exit code.
#![cfg(target_os = "linux")]
#![cfg(test)]

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BINARY: &str = env!("CARGO_BIN_EXE_wros-boot");

#[test]
fn the_console_uses_sixteen_colours_even_when_the_environment_claims_rgb() {
    let console = Console::start(
        80,
        25,
        &[("COLORTERM", "truecolor"), ("FORCE_COLOR", "truecolor")],
    );
    {
        let parser = console.screen.lock().unwrap();
        let mut coloured = false;
        for row in 0..25 {
            for column in 0..80 {
                let colour = parser.screen().cell(row, column).unwrap().fgcolor();
                assert!(!matches!(colour, vt100::Color::Rgb(..)));
                if let vt100::Color::Idx(index) = colour {
                    assert!(index < 16);
                    coloured |= !matches!(index, 0 | 7 | 8 | 15);
                }
            }
        }
        assert!(coloured, "the accent must reach the terminal as a colour");
    }
    console.type_bytes(b"\x1b");
    let (code, stdout, stderr) = console.finish();
    assert_eq!((code, stdout, stderr), (10, vec![], vec![]));
}

struct Console {
    master: Arc<OwnedFd>,
    screen: Arc<Mutex<vt100::Parser>>,
    child: Child,
}

/// A test that fails doesn't leave its screen running.
impl Drop for Console {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Console {
    fn start(width: u16, height: u16, env: &[(&str, &str)]) -> Self {
        Self::start_mode(
            &["unlock", "Please unlock disk sda3_crypt: "],
            width,
            height,
            env,
            "Type your disk password",
        )
    }

    /// `mode` is wros-boot's subcommand and its arguments; `ready` the text to wait for.
    fn start_mode(
        mode: &[&str],
        width: u16,
        height: u16,
        env: &[(&str, &str)],
        ready: &str,
    ) -> Self {
        let (mut master, mut slave) = (0, 0);
        let size = libc::winsize {
            ws_row: height,
            ws_col: width,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let opened = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &size,
            )
        };
        assert_eq!(opened, 0);
        let (master, slave) =
            unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        let mut name = [0 as libc::c_char; 128];
        assert_eq!(
            unsafe { libc::ttyname_r(slave.as_raw_fd(), name.as_mut_ptr(), name.len()) },
            0
        );
        let path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }
            .to_str()
            .unwrap()
            .to_string();
        let mut command = Command::new(BINARY);
        // The console's hang-up has to reach it, also when the tests run under `nohup`: a signal
        // that is ignored here would be ignored there too.
        unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGHUP, libc::SIG_DFL);
                Ok(())
            });
        }
        let child = command
            .args(mode)
            .args(["--tty", &path, "--theme", "/nonexistent"])
            .env_clear()
            .envs(env.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let master = Arc::new(master);
        let screen = Arc::new(Mutex::new(vt100::Parser::new(
            std::num::NonZero::new(height).unwrap(),
            std::num::NonZero::new(width).unwrap(),
            0,
        )));
        {
            let (master, screen) = (Arc::clone(&master), Arc::clone(&screen));
            std::thread::spawn(move || {
                let mut buf = [0u8; 65536];
                loop {
                    let n = unsafe {
                        libc::read(master.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len())
                    };
                    if n <= 0 {
                        break;
                    }
                    screen.lock().unwrap().process(&buf[..n as usize]);
                }
            });
        }
        let mut console = Self {
            master,
            screen,
            child,
        };
        let end = Instant::now() + Duration::from_secs(60);
        while !console.screen().contains(ready) {
            if let Some(status) = console.child.try_wait().unwrap() {
                let mut err = String::new();
                console
                    .child
                    .stderr
                    .take()
                    .unwrap()
                    .read_to_string(&mut err)
                    .unwrap();
                panic!("wros-boot exited early ({status}): {err}");
            }
            assert!(
                Instant::now() < end,
                "waited for the first screen
{}",
                console.screen()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(slave);
        console
    }

    fn screen(&self) -> String {
        self.screen.lock().unwrap().screen().contents()
    }

    fn until(&self, what: &str, ready: impl Fn(&str) -> bool) {
        let end = Instant::now() + Duration::from_secs(60);
        while !ready(&self.screen()) {
            assert!(Instant::now() < end, "waited for {what}\n{}", self.screen());
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn type_bytes(&self, bytes: &[u8]) {
        let n = unsafe { libc::write(self.master.as_raw_fd(), bytes.as_ptr().cast(), bytes.len()) };
        assert_eq!(n, bytes.len() as isize);
    }

    /// Exit code and everything written to standard output and standard error.
    fn finish(mut self) -> (i32, Vec<u8>, Vec<u8>) {
        let end = Instant::now() + Duration::from_secs(60);
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < end,
                "wros-boot never exited\n{}",
                self.screen()
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        self.child
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut out)
            .unwrap();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_end(&mut err)
            .unwrap();
        (status.code().unwrap_or(-1), out, err)
    }
}

#[test]
fn the_password_reaches_standard_output_once_exactly_as_typed() {
    let console = Console::start(100, 37, &[]);
    console.type_bytes("pässwortXY".as_bytes());
    console.until("ten dots", |s| s.contains("* * * * * * * * * *"));
    // Backspace twice, an arrow key that does nothing, then Enter.
    console.type_bytes(b"\x7f\x7f\x1b[D");
    console.until("eight dots", |s| {
        s.contains("* * * * * * * *") && !s.contains("* * * * * * * * *")
    });
    assert!(!console.screen().contains("pässwort"));
    console.type_bytes(b"\r");
    let (code, out, err) = console.finish();
    assert_eq!(code, 0);
    assert_eq!(out, "pässwort".as_bytes(), "no newline, nothing else");
    assert!(err.is_empty());
}

#[test]
fn esc_asks_for_the_text_prompt_and_writes_nothing() {
    let console = Console::start(80, 25, &[]);
    console.type_bytes(b"half-typed");
    console.type_bytes(b"\x1b");
    let (code, out, err) = console.finish();
    assert_eq!(code, 10);
    assert!(out.is_empty() && err.is_empty());
}

#[test]
fn a_console_that_goes_away_ends_with_nothing_written() {
    let console = Console::start(80, 25, &[]);
    console.type_bytes(b"secret");
    console.until("dots", |s| s.contains("* * *"));
    // Hang up the terminal, as when the console is lost.
    let master = Arc::clone(&console.master);
    unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSIG, libc::SIGHUP) };
    let pid = console.child.id() as i32;
    unsafe { libc::kill(pid, libc::SIGHUP) };
    let (code, out, _) = console.finish();
    assert_ne!(code, 0);
    assert!(out.is_empty());
}

#[test]
fn a_wrong_try_is_counted_on_screen() {
    let console = Console::start(
        100,
        37,
        &[("CRYPTTAB_TRIED", "2"), ("CRYPTTAB_OPTION_tries", "3")],
    );
    console.until("the try count", |s| s.contains("Try 3 of 3."));
    console.type_bytes(b"\x1b");
    assert_eq!(console.finish().0, 10);
}

#[test]
fn without_a_console_it_fails_fast_and_quietly() {
    let output = Command::new(BINARY)
        .args(["unlock", "--tty", "/nonexistent/console"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(20));
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
    let output = Command::new(BINARY).output().unwrap();
    assert_eq!(output.status.code(), Some(20));
}

fn progress_file(tag: &str, value: &str) -> std::path::PathBuf {
    let path =
        std::env::temp_dir().join(format!("wros-boot-progress-{tag}-{}", std::process::id()));
    std::fs::write(&path, value).unwrap();
    path
}

fn progress_writer(path: &Path) -> File {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
        {
            Ok(writer) => return writer,
            Err(error)
                if error.raw_os_error() == Some(libc::ENXIO) && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => panic!("waiting for the splash progress reader: {error}"),
        }
    }
}

fn wait_for_console_read(console: &Console, bytes: &[u8]) {
    let pid = console.child.id();
    // Use the drawing thread's counter. Progress-file reads on the sampler thread don't count.
    let read_bytes = || -> u64 {
        let io = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/io")).unwrap();
        io.lines()
            .find_map(|line| line.strip_prefix("rchar: "))
            .unwrap()
            .parse()
            .unwrap()
    };
    let before = read_bytes();
    console.type_bytes(bytes);
    console.until("the splash to read the test input", |_| {
        read_bytes() >= before + bytes.len() as u64
    });
}

#[test]
fn the_progress_screen_follows_systemd_and_stops_when_asked_without_a_flash() {
    let file = progress_file("follow", "");
    std::fs::remove_file(&file).unwrap();
    let path = std::ffi::CString::new(file.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    let console = Console::start_mode(
        &["splash", "--progress-file", file.to_str().unwrap()],
        100,
        37,
        &[],
        "Starting WrOS",
    );
    // Serve zero first. The next FIFO open acknowledges that the sampler published it.
    let watch = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    assert!(watch >= 0);
    let watch = unsafe { OwnedFd::from_raw_fd(watch) };
    assert!(
        unsafe {
            libc::inotify_add_watch(watch.as_raw_fd(), path.as_ptr(), libc::IN_CLOSE_NOWRITE)
        } >= 0
    );
    let mut closed = libc::pollfd {
        fd: watch.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let mut first = progress_writer(&file);
    first.write_all(b"d 0\n").unwrap();
    drop(first);
    // Wait for the original reader to close before pairing with the next open.
    assert_eq!(
        unsafe { libc::poll(&mut closed, 1, 20_000) },
        1,
        "the splash did not close its first sample"
    );
    let next = progress_writer(&file);
    // Two reads (the splash reads at most 64 bytes per tick) guarantee a drawing tick after
    // publication. The caption alone can appear before the zero reading reaches the drawing loop.
    wait_for_console_read(&console, &[b'x'; 128]);
    std::fs::rename(progress_file("quarter", "d 0.25\n"), &file).unwrap();
    drop(next);
    console.until("a quarter", |s| {
        s.contains(&format!("|{}{}|", "#".repeat(8), " ".repeat(25)))
    });
    assert!(
        console
            .screen()
            .contains("+----------------+----------------+")
    );
    std::fs::rename(progress_file("three-quarters", "d 0.75\n"), &file).unwrap();
    console.until("three quarters", |s| {
        s.contains(&format!("|{}{}|", "#".repeat(25), " ".repeat(8)))
    });
    // Keys typed while starting are never echoed.
    wait_for_console_read(&console, b"typed during boot");
    assert!(!console.screen().contains("typed during boot"));
    // systemd stops it as the login screen starts: it ends at once and leaves its last frame.
    unsafe { libc::kill(console.child.id() as i32, libc::SIGTERM) };
    let screen_before = console.screen();
    let (code, out, err) = console.finish();
    assert_eq!(code, 0);
    assert!(out.is_empty() && err.is_empty());
    assert!(screen_before.contains("Starting WrOS"));
    std::fs::remove_file(file).unwrap();
}

#[test]
fn the_progress_screen_ends_by_itself_once_the_start_is_complete() {
    let file = progress_file("done", "d 1.0\n");
    let path = file.to_str().unwrap().to_string();
    let console = Console::start_mode(
        &["splash", "--progress-file", &path],
        80,
        25,
        &[],
        "Starting WrOS",
    );
    let started = Instant::now();
    let (code, _, _) = console.finish();
    assert_eq!(code, 0);
    assert!(started.elapsed() < Duration::from_secs(6));
    std::fs::remove_file(file).unwrap();
}
