#[cfg(target_os = "linux")]
fn main() {
    // Fixed errors only. Never format backend frames, answers or panic payloads.
    std::panic::set_hook(Box::new(|_| {}));
    if let Err(reason) = linux::run() {
        eprintln!(
            "WrOS installation frontend stopped: {reason}. Installation status must be checked by its supervisor."
        );
        std::process::exit(if reason == "Installer cancelled" {
            2
        } else {
            1
        });
    }
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The WrOS installer requires Linux.");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
mod linux {
    use ratatui::{
        Terminal,
        backend::{Backend, ClearType, CrosstermBackend, WindowSize},
        buffer::Cell,
        crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        layout::{Position, Size},
    };
    use std::{
        collections::VecDeque,
        fs::{self, File},
        io::{self, BufReader, Read, Write},
        os::{
            fd::{AsRawFd, FromRawFd, OwnedFd},
            unix::{
                fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
                net::UnixStream,
            },
        },
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        time::Duration,
    };
    use wros_installer::{Exchange, Result, Session};

    struct TerminalGuard {
        restore_console: bool,
    }

    impl Drop for TerminalGuard {
        fn drop(&mut self) {
            if self.restore_console {
                unsafe {
                    libc::tcflush(0, libc::TCIFLUSH);
                }
                ratatui::restore();
            }
        }
    }

    fn mark_ready_at(path: &Path) {
        if !path.is_absolute() {
            return;
        }
        let _ = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path);
    }

    fn mark_installer_ready() {
        if let Some(path) = std::env::var_os("WROS_INSTALLER_READY_FILE") {
            mark_ready_at(Path::new(&path));
        }
    }

    fn drain_console() -> Result<()> {
        for _ in 0..256 {
            if !event::poll(Duration::ZERO).map_err(|_| "Input poll failed")? {
                return if unsafe { libc::tcflush(0, libc::TCIFLUSH) } == 0 {
                    Ok(())
                } else {
                    Err("Input flush failed")
                };
            }
            let _ = event::read().map_err(|_| "Input read failed")?;
        }
        Err("Excessive typeahead")
    }

    enum InstallerBackend {
        Wayland {
            presenter: Box<wros_wayland::Presenter>,
            queued: VecDeque<Event>,
            ready_marked: bool,
        },
        Console(CrosstermBackend<io::Stdout>),
    }

    const LAYOUT_FAILED: &str = "WrOS could not switch the keyboard to that layout. \
        Press Enter to try again, or choose another one. Nothing on the disk has changed.";

    // Require a single successful raw IPC reply for each fixed command.
    fn layout_accepted(ok: bool, output: &[u8]) -> bool {
        let Ok(mut rest) = std::str::from_utf8(output) else {
            return false;
        };
        for token in ["[", "{", "\"success\"", ":", "true", "}", "]"] {
            let Some(tail) = rest.trim_start().strip_prefix(token) else {
                return false;
            };
            rest = tail;
        }
        ok && rest.trim().is_empty()
    }

    fn set_layout(variant: &str) -> Result<()> {
        use std::process::{Command, Stdio};
        let variant = if variant.is_empty() { "\"\"" } else { variant };
        for (key, value) in [("xkb_layout", "us"), ("xkb_variant", variant)] {
            let reply = Command::new("/run/current-system/sw/bin/timeout")
                .args([
                    "-s",
                    "KILL",
                    "3",
                    "/run/current-system/sw/bin/swaymsg",
                    "-r",
                    "input",
                    "type:keyboard",
                    key,
                    value,
                ])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .map_err(|_| "Could not switch keyboard layout")?;
            if !layout_accepted(reply.status.success(), &reply.stdout) {
                return Err("Installer keyboard layout was not confirmed");
            }
        }
        Ok(())
    }

    impl InstallerBackend {
        fn init_wayland() -> Result<Self> {
            let presenter = wros_wayland::Presenter::connect_toplevel(
                wros_wayland::WindowConfig::new("wros.installer", "WrOS Installer"),
            )
            .map_err(|_| "Wayland setup failed")?;
            Ok(Self::Wayland {
                presenter: Box::new(presenter),
                queued: VecDeque::new(),
                ready_marked: false,
            })
        }

        fn init_console() -> Result<Self> {
            use ratatui::crossterm::{
                execute,
                terminal::{EnterAlternateScreen, enable_raw_mode},
            };
            enable_raw_mode().map_err(|_| "Terminal setup failed")?;
            execute!(io::stdout(), EnterAlternateScreen).map_err(|_| "Terminal setup failed")?;
            Ok(Self::Console(CrosstermBackend::new(io::stdout())))
        }

        fn drain_input(&mut self) -> Result<()> {
            match self {
                Self::Wayland {
                    presenter, queued, ..
                } => {
                    queued.clear();
                    presenter.drain_input().map_err(|_| "Input flush failed")
                }
                Self::Console(_) => drain_console(),
            }
        }

        fn has_pending_input(&self) -> Result<bool> {
            match self {
                Self::Wayland { queued, .. } => Ok(!queued.is_empty()),
                Self::Console(_) => {
                    event::poll(Duration::ZERO).map_err(|_| "Installer input poll failed")
                }
            }
        }

        fn poll_event(&mut self, timeout: Duration) -> Result<Option<Event>> {
            match self {
                Self::Wayland {
                    presenter,
                    queued,
                    ready_marked,
                } => {
                    if let Some(ev) = queued.pop_front() {
                        return Ok(Some(ev));
                    }
                    let raw = presenter
                        .poll_events(timeout)
                        .map_err(|_| "Installer display disconnected")?;
                    for ev in &raw {
                        match ev {
                            wros_wayland::WindowEvent::FrameDone { .. } => {
                                if !*ready_marked
                                    && presenter
                                        .primary_window()
                                        .is_some_and(|id| presenter.first_frame_committed(id))
                                {
                                    mark_installer_ready();
                                    *ready_marked = true;
                                }
                            }
                            wros_wayland::WindowEvent::CloseRequested { .. } => {
                                return Err("Installer cancelled");
                            }
                            _ => {
                                if let Some(ct) = wros_wayland::to_crossterm_event(ev) {
                                    queued.push_back(ct);
                                }
                            }
                        }
                    }
                    Ok(queued.pop_front())
                }
                Self::Console(_) => {
                    if !event::poll(timeout).map_err(|_| "Installer input poll failed")? {
                        return Ok(None);
                    }
                    event::read()
                        .map(Some)
                        .map_err(|_| "Installer input failed")
                }
            }
        }
    }

    impl Backend for InstallerBackend {
        type Error = io::Error;

        fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
        where
            I: Iterator<Item = (u16, u16, &'a Cell)>,
        {
            match self {
                Self::Wayland { presenter, .. } => presenter.draw(content),
                Self::Console(inner) => inner.draw(content),
            }
        }

        fn hide_cursor(&mut self) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.hide_cursor(),
                Self::Console(inner) => inner.hide_cursor(),
            }
        }

        fn show_cursor(&mut self) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.show_cursor(),
                Self::Console(inner) => inner.show_cursor(),
            }
        }

        fn get_cursor_position(&mut self) -> io::Result<Position> {
            match self {
                Self::Wayland { presenter, .. } => presenter.get_cursor_position(),
                Self::Console(inner) => inner.get_cursor_position(),
            }
        }

        fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.set_cursor_position(position),
                Self::Console(inner) => inner.set_cursor_position(position),
            }
        }

        fn clear(&mut self) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.clear(),
                Self::Console(inner) => inner.clear(),
            }
        }

        fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.clear_region(clear_type),
                Self::Console(inner) => inner.clear_region(clear_type),
            }
        }

        fn size(&self) -> io::Result<Size> {
            match self {
                Self::Wayland { presenter, .. } => presenter.size(),
                Self::Console(inner) => inner.size(),
            }
        }

        fn window_size(&mut self) -> io::Result<WindowSize> {
            match self {
                Self::Wayland { presenter, .. } => presenter.window_size(),
                Self::Console(inner) => inner.window_size(),
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.flush(),
                Self::Console(inner) => Backend::flush(inner),
            }
        }
    }

    fn open_frontend_fd(raw: &str) -> Result<File> {
        let fd = raw
            .parse::<i32>()
            .map_err(|_| "Invalid installer descriptor")?;
        if !(3..1024).contains(&fd) {
            return Err("Installer process isolation failed");
        }
        let mut kind = 0i32;
        let mut len = std::mem::size_of::<i32>() as libc::socklen_t;
        if unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_TYPE,
                (&mut kind as *mut i32).cast(),
                &mut len,
            )
        } != 0
            || kind != libc::SOCK_STREAM
        {
            return Err("Installer socket required");
        }
        let mut domain = 0i32;
        let mut len = std::mem::size_of::<i32>() as libc::socklen_t;
        if unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_DOMAIN,
                (&mut domain as *mut i32).cast(),
                &mut len,
            )
        } != 0
            || domain != libc::AF_UNIX
        {
            return Err("Local installer socket required");
        }
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    fn peer_uid(stream: &UnixStream) -> Result<u32> {
        let mut cred = libc::ucred {
            pid: 0,
            uid: u32::MAX,
            gid: u32::MAX,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        if unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        } != 0
            || len as usize != std::mem::size_of::<libc::ucred>()
        {
            return Err("Installer peer credentials unavailable");
        }
        Ok(cred.uid)
    }

    fn connect_frontend_socket(path: &Path, expected_peer_uid: u32) -> Result<File> {
        if !path.is_absolute() {
            return Err("Invalid installer socket path");
        }
        let parent = path.parent().ok_or("Invalid installer socket path")?;
        let parent_meta =
            fs::symlink_metadata(parent).map_err(|_| "Installer socket unavailable")?;
        let my_uid = unsafe { libc::geteuid() };
        if !parent_meta.file_type().is_dir()
            || parent_meta.uid() != my_uid
            || (parent_meta.mode() & 0o077) != 0
        {
            return Err("Untrusted installer socket directory");
        }
        let sock_meta = fs::symlink_metadata(path).map_err(|_| "Installer socket unavailable")?;
        if !sock_meta.file_type().is_socket()
            || sock_meta.uid() != my_uid
            || (sock_meta.mode() & 0o077) != 0
        {
            return Err("Untrusted installer socket");
        }
        let stream = UnixStream::connect(path).map_err(|_| "Installer socket connect failed")?;
        if peer_uid(&stream)? != expected_peer_uid {
            return Err("Untrusted installer supervisor peer");
        }
        Ok(File::from(OwnedFd::from(stream)))
    }

    pub fn run() -> Result<()> {
        let args = std::env::args().skip(1).collect::<Vec<_>>();
        if args.len() != 2 || !matches!(args[0].as_str(), "--frontend-fd" | "--frontend-socket") {
            return Err("Installer supervisor required");
        }
        let use_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::geteuid() } == 0
            || unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) } != 0
            || unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0
            || (!use_wayland && (0..3).any(|n| unsafe { libc::isatty(n) } != 1))
        {
            return Err("Installer process isolation failed");
        }
        let mut channel = if args[0] == "--frontend-fd" {
            open_frontend_fd(&args[1])?
        } else {
            connect_frontend_socket(Path::new(&args[1]), 0)?
        };
        let incoming = channel
            .try_clone()
            .map_err(|_| "Installer channel unavailable")?;
        let (send, receive) = mpsc::sync_channel(0);
        std::thread::spawn(move || {
            let mut reader = BufReader::with_capacity(1, incoming);
            loop {
                let result = wros_installer::read_line(&mut reader);
                let ended = !matches!(result, Ok(Some(_)));
                if send.send(result).is_err() || ended {
                    break;
                }
            }
        });
        let stop = Arc::new(AtomicBool::new(false));
        for signal in [libc::SIGINT, libc::SIGHUP, libc::SIGTERM] {
            signal_hook::flag::register(signal, stop.clone()).map_err(|_| "Signal setup failed")?;
        }
        let backend = if use_wayland {
            InstallerBackend::init_wayland()?
        } else {
            InstallerBackend::init_console()?
        };
        let _guard = TerminalGuard {
            restore_console: !use_wayland,
        };
        let mut terminal = Terminal::new(backend).map_err(|_| "Terminal setup failed")?;
        terminal.backend_mut().drain_input()?;
        let mut session = Session::default();
        let theme = (|| {
            let path = std::path::PathBuf::from(std::env::var_os("HOME")?)
                .join(".config/grimoire/theme.toml");
            let mut saved = String::new();
            File::open(path)
                .ok()?
                .take(65_537)
                .read_to_string(&mut saved)
                .ok()?;
            (saved.len() <= 65_536).then(|| wros_shell::grimoire_theme::from_config(&saved))
        })()
        .unwrap_or_else(wros_shell::grimoire_theme::default_theme);
        let (mut scroll, mut help) = (0u16, false);
        let mut dirty = true;
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err("Installer interrupted");
            }
            // Wait on the backend channel only when keyboard input is idle.
            // Both protocol bursts and buffered key bursts must run without
            // a fixed delay on each message or character.
            let keyboard_pending = terminal.backend().has_pending_input()?;
            let wait = if keyboard_pending {
                Duration::ZERO
            } else {
                Duration::from_millis(15)
            };
            match receive.recv_timeout(wait) {
                Ok(first) => {
                    dirty = true;
                    let mut next = Some(first);
                    for _ in 0..64 {
                        let Some(result) = next.take() else {
                            break;
                        };
                        let line = result?.ok_or("Installer backend disconnected")?;
                        match session.command(&line)? {
                            Exchange::Reply(response) => {
                                channel
                                    .write_all(response.as_bytes())
                                    .and_then(|_| channel.write_all(b"\n"))
                                    .map_err(|_| "Installer reply failed")?;
                                match receive.try_recv() {
                                    Ok(more) => next = Some(more),
                                    Err(mpsc::TryRecvError::Empty) => break,
                                    Err(mpsc::TryRecvError::Disconnected) => {
                                        return Err("Installer reader stopped");
                                    }
                                }
                            }
                            Exchange::Show => {
                                terminal.backend_mut().drain_input()?;
                                scroll = 0;
                                help = false;
                                break;
                            }
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Installer reader stopped");
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if dirty {
                terminal
                    .draw(|frame| wros_installer::ui::render(frame, &session, &theme, scroll, help))
                    .map_err(|_| "Installer rendering failed")?;
                dirty = false;
            }
            let Some(ev) = terminal.backend_mut().poll_event(Duration::ZERO)? else {
                continue;
            };
            let key = match ev {
                Event::Key(key) => key,
                Event::Resize(..) => {
                    dirty = true;
                    continue;
                }
                _ => continue,
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            if key.modifiers.contains(KeyModifiers::CONTROL) {
                if key.code == KeyCode::Char('c') {
                    return Err("Installer cancelled");
                }
                continue;
            }
            if help {
                dirty = true;
                match key.code {
                    KeyCode::F(1) | KeyCode::Esc => {
                        help = false;
                        scroll = 0;
                    }
                    KeyCode::PageDown => scroll = scroll.saturating_add(8),
                    KeyCode::PageUp => scroll = scroll.saturating_sub(8),
                    _ => {}
                }
                continue;
            }
            // A password has a constant placeholder. Typing into it does not
            // repaint the terminal or expose credential length through frames.
            dirty = !(session
                .active()
                .is_some_and(|q| q.kind == wros_installer::Kind::Password)
                && matches!(key.code, KeyCode::Char(_) | KeyCode::Backspace));
            let response = match key.code {
                KeyCode::F(1) => {
                    help = !help;
                    None
                }
                KeyCode::PageDown => {
                    scroll = scroll.saturating_add(8);
                    None
                }
                KeyCode::PageUp => {
                    scroll = scroll.saturating_sub(8);
                    None
                }
                KeyCode::Enter => {
                    scroll = 0;
                    if let InstallerBackend::Wayland {
                        presenter, queued, ..
                    } = terminal.backend_mut()
                        && let Some(variant) = session.keyboard_variant()?
                    {
                        if set_layout(variant).is_err() {
                            // Stay here and say so. Nothing is typed or erased until a layout
                            // is confirmed.
                            if let Some(question) = session.active_mut() {
                                question.detail = LAYOUT_FAILED.into();
                            }
                            dirty = true;
                            continue;
                        }
                        // Consume the new keymap and discard typeahead from the old layout.
                        queued.clear();
                        let events = presenter
                            .poll_events_allow_empty_read(Duration::from_millis(100))
                            .map_err(|_| "Could not refresh keyboard layout")?;
                        if events.iter().any(|event| {
                            matches!(event, wros_wayland::WindowEvent::CloseRequested { .. })
                        }) {
                            return Err("Installer cancelled");
                        }
                    }
                    session.advance()
                }
                KeyCode::Esc => {
                    scroll = 0;
                    session.back()
                }
                code => {
                    if let Some(q) = session.active_mut() {
                        match code {
                            KeyCode::Up => q.move_by(-1),
                            KeyCode::Down => q.move_by(1),
                            KeyCode::Backspace => q.erase(),
                            KeyCode::Char(' ') if q.kind == wros_installer::Kind::Multiselect => {
                                q.toggle()
                            }
                            KeyCode::Char(c) => q.type_char(c),
                            _ => {}
                        }
                    }
                    None
                }
            };
            if let Some(response) = response {
                terminal.backend_mut().drain_input()?;
                channel
                    .write_all(response.as_bytes())
                    .and_then(|_| channel.write_all(b"\n"))
                    .map_err(|_| "Installer acknowledgment failed")?;
            }
            // Prevent old credential keystrokes entering a following field.
            if matches!(key.code, KeyCode::Enter | KeyCode::Esc) {
                terminal.backend_mut().drain_input()?;
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::os::unix::{
            fs::{PermissionsExt, symlink},
            net::UnixListener,
        };

        #[test]
        fn installer_requires_successful_layout_reply() {
            let ok = br#"[ { "success": true } ]"#;
            assert!(layout_accepted(true, ok));
            assert!(!layout_accepted(false, ok));
            for bad in [b"".as_slice(), b"[]", br#"[{"success":false}]"#, b"bad"] {
                assert!(!layout_accepted(true, bad));
            }
        }

        #[test]
        fn frontend_socket_accepts_expected_peer_uid_and_refuses_wrong_uid() {
            let dir = std::env::temp_dir()
                .join(format!("wros-installer-sock-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create test dir");
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("chmod dir");
            let sock_path = dir.join("debconf.sock");
            let listener = UnixListener::bind(&sock_path).expect("bind unix socket");
            fs::set_permissions(&sock_path, fs::Permissions::from_mode(0o600)).expect("chmod sock");

            let my_uid = unsafe { libc::geteuid() };
            let wrong_uid = my_uid.wrapping_add(1);

            let accept_handle = std::thread::spawn(move || {
                let _c1 = listener.accept().expect("accept 1");
                let _c2 = listener.accept().expect("accept 2");
            });

            assert!(connect_frontend_socket(&sock_path, my_uid).is_ok());
            assert_eq!(
                connect_frontend_socket(&sock_path, wrong_uid).unwrap_err(),
                "Untrusted installer supervisor peer"
            );
            accept_handle.join().expect("join accept thread");
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn frontend_socket_refuses_symlinks_and_loose_permissions() {
            let dir = std::env::temp_dir()
                .join(format!("wros-installer-sym-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create test dir");
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).expect("chmod dir");
            let real_sock = dir.join("real.sock");
            let _listener = UnixListener::bind(&real_sock).expect("bind unix socket");
            fs::set_permissions(&real_sock, fs::Permissions::from_mode(0o600)).expect("chmod sock");
            let link = dir.join("link.sock");
            symlink(&real_sock, &link).expect("create symlink");

            let my_uid = unsafe { libc::geteuid() };
            assert_eq!(
                connect_frontend_socket(&link, my_uid).unwrap_err(),
                "Untrusted installer socket"
            );

            // Loose socket mode (0644) must be refused.
            fs::set_permissions(&real_sock, fs::Permissions::from_mode(0o644))
                .expect("chmod loose sock");
            assert_eq!(
                connect_frontend_socket(&real_sock, my_uid).unwrap_err(),
                "Untrusted installer socket"
            );

            // Loose directory mode (0755) must be refused.
            fs::set_permissions(&real_sock, fs::Permissions::from_mode(0o600))
                .expect("restore sock mode");
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("chmod loose dir");
            assert_eq!(
                connect_frontend_socket(&real_sock, my_uid).unwrap_err(),
                "Untrusted installer socket directory"
            );
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn mark_ready_at_writes_regular_file_and_refuses_symlinks_and_relative_paths() {
            let dir = std::env::temp_dir()
                .join(format!("wros-installer-ready-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create test dir");

            let ready = dir.join("ready");
            mark_ready_at(&ready);
            assert!(ready.is_file());

            let target = dir.join("target");
            let link = dir.join("link");
            symlink(&target, &link).expect("create symlink");
            mark_ready_at(&link);
            assert!(!target.exists());

            mark_ready_at(Path::new("relative-ready-file"));
            assert!(!Path::new("relative-ready-file").exists());

            let _ = fs::remove_dir_all(&dir);
        }
    }
}
