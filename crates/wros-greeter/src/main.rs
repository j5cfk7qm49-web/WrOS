#[cfg(target_os = "linux")]
#[expect(
    clippy::unwrap_used,
    reason = "login failures use fixed strings without NUL bytes"
)]
fn main() {
    // Never format an authentication value or panic payload on screen/in logs.
    std::panic::set_hook(Box::new(|_| {}));
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--lock-message")])
    {
        // A write-only presentation command. It never sets up the greeter,
        // opens a terminal, reads stdin or connects to the login service.
        use std::io::Write;
        if std::io::stdout()
            .write_all(wros_greeter::lock_message(linux::local_time()).as_bytes())
            .is_err()
        {
            std::process::exit(1);
        }
        return;
    }
    if let Err(reason) = linux::run() {
        // Only fixed internal diagnostics reach syslog, never PAM/wire strings.
        let message = std::ffi::CString::new(reason).unwrap();
        unsafe {
            libc::syslog(
                libc::LOG_ERR,
                c"wros-greeter: %s".as_ptr(),
                message.as_ptr(),
            );
        }
        eprintln!("WrOS login unavailable. Use the authenticated maintenance console.");
        std::process::exit(1);
    }
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("WrOS greeter requires Linux and greetd.");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
mod linux {
    use ratatui::{
        backend::{Backend, ClearType, WindowSize},
        buffer::Cell,
        crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
        layout::{Position, Size},
    };
    use std::{
        collections::VecDeque,
        io::{self, Read},
        net::Shutdown,
        path::Path,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        time::{Duration, Instant},
    };
    use wros_greeter::{
        Conversation, Phase, Request,
        form::{Action, Form},
        keyboard, power,
        transport::Client,
    };

    pub use wros_greeter::local_time;

    /// A fixed notice for the journal; never a PAM or wire string.
    fn info(message: &'static std::ffi::CStr) {
        unsafe {
            libc::syslog(
                libc::LOG_INFO,
                c"wros-greeter: %s".as_ptr(),
                message.as_ptr(),
            );
        }
    }

    struct TerminalGuard {
        restore_console: bool,
    }

    fn mark_ready_at(path: &Path) {
        use std::os::unix::fs::OpenOptionsExt;
        if !path.is_absolute() {
            return;
        }
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path);
    }

    fn mark_greeter_ready() {
        if let Some(path) = std::env::var_os("WROS_GREETER_READY_FILE") {
            mark_ready_at(Path::new(&path));
        }
    }

    enum GreeterBackend {
        Wayland {
            presenter: Box<wros_wayland::Presenter>,
            queued: VecDeque<Event>,
            ready_marked: bool,
        },
        Console(Box<wros_graphics::Screen<io::Stdout>>),
    }

    impl GreeterBackend {
        fn init() -> Result<(Self, bool), &'static str> {
            if std::env::var_os("WAYLAND_DISPLAY").is_some()
                && let Ok(presenter) = wros_wayland::Presenter::connect_toplevel(
                    wros_wayland::WindowConfig::new("wros.greeter", "WrOS Sign in"),
                )
            {
                return Ok((
                    Self::Wayland {
                        presenter: Box::new(presenter),
                        queued: VecDeque::new(),
                        ready_marked: false,
                    },
                    false,
                ));
            }
            use ratatui::crossterm::{
                execute,
                terminal::{EnterAlternateScreen, enable_raw_mode},
            };
            let tty = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")
                .map_err(|_| "terminal initialization failed")?;
            enable_raw_mode().map_err(|_| "terminal initialization failed")?;
            let screen =
                wros_graphics::Screen::new(io::stdout(), !wros_graphics::text_start(), &tty);
            if !screen.graphical() {
                execute!(io::stdout(), EnterAlternateScreen)
                    .map_err(|_| "terminal initialization failed")?;
            }
            Ok((Self::Console(Box::new(screen)), true))
        }

        fn graphical(&self) -> bool {
            match self {
                Self::Wayland { .. } => true,
                Self::Console(screen) => screen.graphical(),
            }
        }

        fn drain_input(&mut self) -> Result<(), &'static str> {
            match self {
                Self::Wayland {
                    presenter, queued, ..
                } => {
                    queued.clear();
                    presenter
                        .drain_prompt_input()
                        .map_err(|_| "wayland input drain failed")
                }
                Self::Console(_) => drain_console_input(),
            }
        }

        fn poll_event(&mut self, timeout: Duration) -> Result<Option<Event>, &'static str> {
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
                        .map_err(|_| "wayland poll failed")?;
                    for ev in &raw {
                        if matches!(ev, wros_wayland::WindowEvent::FrameDone { .. })
                            && !*ready_marked
                            && presenter
                                .primary_window()
                                .is_some_and(|id| presenter.first_frame_committed(id))
                        {
                            mark_greeter_ready();
                            *ready_marked = true;
                        }
                        if let Some(ct) = wros_wayland::to_crossterm_event(ev) {
                            queued.push_back(ct);
                        }
                    }
                    Ok(queued.pop_front())
                }
                Self::Console(_) => {
                    if !event::poll(timeout).map_err(|_| "terminal poll failed")? {
                        return Ok(None);
                    }
                    event::read().map(Some).map_err(|_| "terminal read failed")
                }
            }
        }
    }

    impl Backend for GreeterBackend {
        type Error = io::Error;

        fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
        where
            I: Iterator<Item = (u16, u16, &'a Cell)>,
        {
            match self {
                Self::Wayland { presenter, .. } => presenter.draw(content),
                Self::Console(screen) => screen.draw(content),
            }
        }

        fn hide_cursor(&mut self) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.hide_cursor(),
                Self::Console(screen) => screen.hide_cursor(),
            }
        }

        fn show_cursor(&mut self) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.show_cursor(),
                Self::Console(screen) => screen.show_cursor(),
            }
        }

        fn get_cursor_position(&mut self) -> io::Result<Position> {
            match self {
                Self::Wayland { presenter, .. } => presenter.get_cursor_position(),
                Self::Console(screen) => screen.get_cursor_position(),
            }
        }

        fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.set_cursor_position(position),
                Self::Console(screen) => screen.set_cursor_position(position),
            }
        }

        fn clear(&mut self) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.clear(),
                Self::Console(screen) => screen.clear(),
            }
        }

        fn clear_region(&mut self, kind: ClearType) -> io::Result<()> {
            match self {
                Self::Wayland { presenter, .. } => presenter.clear_region(kind),
                Self::Console(screen) => screen.clear_region(kind),
            }
        }

        fn size(&self) -> io::Result<Size> {
            match self {
                Self::Wayland { presenter, .. } => presenter.size(),
                Self::Console(screen) => screen.size(),
            }
        }

        fn window_size(&mut self) -> io::Result<WindowSize> {
            match self {
                Self::Wayland { presenter, .. } => presenter.window_size(),
                Self::Console(screen) => screen.window_size(),
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            match self {
                Self::Wayland {
                    presenter,
                    ready_marked,
                    ..
                } => {
                    let res = presenter.flush();
                    if !*ready_marked
                        && presenter
                            .primary_window()
                            .is_some_and(|id| presenter.first_frame_committed(id))
                    {
                        mark_greeter_ready();
                        *ready_marked = true;
                    }
                    res
                }
                Self::Console(screen) => screen.flush(),
            }
        }
    }

    fn repaint<B: ratatui::backend::Backend>(terminal: &mut ratatui::Terminal<B>) {
        // After draw, the current buffer is empty. Swapping also resets the
        // previous frame, forcing the next diff to repaint without blanking
        // the physical console or querying the authentication input stream.
        terminal.swap_buffers();
    }
    // Linux console startup/hotplug output can invalidate Ratatui's cached
    // screen without generating an input or resize event. Recover the full
    // prompt while idle; response-only redraws cannot repair a cold-boot wipe.
    fn refresh<B: ratatui::backend::Backend>(
        terminal: &mut ratatui::Terminal<B>,
        last_refresh: &mut Instant,
        now: Instant,
    ) {
        if now.duration_since(*last_refresh) >= Duration::from_secs(1) {
            repaint(terminal);
            *last_refresh = now;
        }
    }
    impl Drop for TerminalGuard {
        fn drop(&mut self) {
            if self.restore_console {
                // Discard typeahead before restoring canonical/echo mode.
                unsafe {
                    libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH);
                }
                ratatui::restore();
            }
        }
    }
    fn drain_console_input() -> Result<(), &'static str> {
        // crossterm may already have parsed events beyond the kernel queue.
        for _ in 0..256 {
            if !event::poll(Duration::ZERO).map_err(|_| "input drain poll failed")? {
                return if unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) } == 0 {
                    Ok(())
                } else {
                    Err("terminal input flush failed")
                };
            }
            let _ = event::read().map_err(|_| "input drain read failed")?;
        }
        Err("excessive terminal typeahead")
    }
    pub fn run() -> Result<(), &'static str> {
        // Defense in depth for a non-root greeter; PAM remains greetd's job.
        let core = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if unsafe { libc::geteuid() } == 0
            || unsafe { libc::setrlimit(libc::RLIMIT_CORE, &core) } != 0
            || unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0
        {
            return Err("process hardening failed");
        }
        let stop = Arc::new(AtomicBool::new(false));
        for signal in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            signal_hook::flag::register(signal, stop.clone())
                .map_err(|_| "signal registration failed")?;
        }
        let path = std::env::var_os("GREETD_SOCK").ok_or("login socket missing")?;
        let mut client = Client::connect(Path::new(&path))?;
        let interrupt = client.interrupter()?;
        let (backend, restore_console) = GreeterBackend::init()?;
        let _terminal_guard = TerminalGuard { restore_console };
        let mut terminal =
            ratatui::Terminal::new(backend).map_err(|_| "terminal initialization failed")?;
        terminal.backend_mut().drain_input()?;
        let mut last_sway_kb_mtime = None;
        keyboard::sync_sway_layout(&mut last_sway_kb_mtime);
        let mut passwd = String::new();
        let accounts = if std::fs::File::open("/etc/passwd")
            .and_then(|file| file.take(1024 * 1024).read_to_string(&mut passwd))
            .is_ok()
        {
            wros_greeter::local_accounts(&passwd)
        } else {
            vec![]
        };
        // The session switcher shows only when the graphical session can start.
        let mut form = Form::new(accounts, true);
        let palette = std::fs::read_to_string("/etc/wros/boot-theme.toml")
            .map(|text| wros_shell::grimoire_theme::from_config(&text))
            .unwrap_or_else(|_| wros_shell::grimoire_theme::default_theme());
        let palette = if terminal.backend().graphical() {
            palette
        } else {
            palette.for_console()
        };
        let (requests, incoming) = mpsc::sync_channel::<Request>(1);
        let (replies, completed) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            while let Ok(request) = incoming.recv() {
                let response = client.exchange(&request);
                drop(request);
                let failed = response.is_err();
                if replies.send(response).is_err() || failed {
                    break;
                }
            }
        });
        let (keyboard_requests, keyboard_incoming) = mpsc::sync_channel::<keyboard::Command>(1);
        let (keyboard_replies, keyboard_completed) = mpsc::sync_channel(1);
        // No terminal reader or PAM state in this worker. An outstanding helper
        // blocks authentication, while the main input loop remains responsive.
        std::thread::spawn(move || {
            while let Ok(command) = keyboard_incoming.recv() {
                let reply = keyboard::execute(&command);
                if keyboard_replies.send((command, reply)).is_err() {
                    break;
                }
            }
        });
        let (power_requests, power_incoming) = mpsc::sync_channel::<power::Action>(1);
        let (power_replies, power_completed) = mpsc::sync_channel(1);
        // Like the keyboard worker: no terminal reader, PAM or account state.
        std::thread::spawn(move || {
            while let Ok(action) = power_incoming.recv() {
                if power_replies
                    .send((action, power::execute(action)))
                    .is_err()
                {
                    break;
                }
            }
        });
        let result = (|| {
            let mut conversation = Conversation::default();
            let mut keyboard = keyboard::Keyboard::default();
            let mut power = power::Power::default();
            let mut last_refresh = Instant::now();
            loop {
                match power_completed.try_recv() {
                    Ok((action, reply)) => {
                        terminal.backend_mut().drain_input()?;
                        power.receive(action, reply);
                        repaint(&mut terminal);
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("power worker disconnected");
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
                if stop.load(Ordering::Relaxed) {
                    // systemd stopping the login for a shutdown or restart the
                    // menu requested is the expected outcome, not a failed login,
                    // even when the stop arrives before systemctl's own reply.
                    return if power.is_busy() {
                        Ok(())
                    } else {
                        Err("login interrupted")
                    };
                }
                match keyboard_completed.try_recv() {
                    Ok((command, reply)) => {
                        terminal.backend_mut().drain_input()?;
                        keyboard.receive(
                            &command,
                            reply.as_deref().map_err(|reason| *reason),
                            Instant::now(),
                        );
                        keyboard::sync_sway_layout(&mut last_sway_kb_mtime);
                        conversation.clear();
                        repaint(&mut terminal);
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("keyboard worker disconnected");
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
                if let Some(command) = keyboard.tick(Instant::now()) {
                    terminal.backend_mut().drain_input()?;
                    keyboard_requests
                        .try_send(command)
                        .map_err(|_| "keyboard queue unavailable")?;
                }
                match completed.try_recv() {
                    Ok(response) => {
                        terminal.backend_mut().drain_input()?;
                        let followup = conversation.receive(response?)?;
                        if conversation.phase == Phase::Username {
                            if std::mem::take(&mut conversation.rejected) {
                                form.retry();
                            } else {
                                form.reset();
                            }
                        }
                        repaint(&mut terminal);
                        if let Some(request) = followup {
                            requests
                                .try_send(request)
                                .map_err(|_| "login request queue unavailable")?;
                        }
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        return Err("login worker disconnected");
                    }
                    Err(mpsc::TryRecvError::Empty) => {}
                }
                if conversation.phase == Phase::Done {
                    terminal.backend_mut().drain_input()?;
                    return Ok(());
                }
                if conversation.phase == Phase::Restart {
                    return Err("login reset after rejected cancellation");
                }
                if Instant::now().duration_since(last_refresh) >= Duration::from_secs(1) {
                    keyboard::sync_sway_layout(&mut last_sway_kb_mtime);
                }
                refresh(&mut terminal, &mut last_refresh, Instant::now());
                terminal
                    .draw(|frame| {
                        if power.open {
                            power.render(frame, (&palette).into());
                        } else if keyboard.open {
                            keyboard.render(frame, Instant::now());
                        } else {
                            wros_greeter::render_themed_with_clock(
                                frame,
                                &conversation,
                                &form,
                                &palette,
                                local_time(),
                            );
                        }
                    })
                    .map_err(|_| "terminal draw failed")?;
                let Some(ev) = terminal
                    .backend_mut()
                    .poll_event(Duration::from_millis(50))?
                else {
                    continue;
                };
                let Event::Key(key) = ev else {
                    continue;
                };
                if key.kind == KeyEventKind::Release {
                    continue;
                }
                if power.open {
                    match key.code {
                        KeyCode::Up => power.choose(-1),
                        KeyCode::Down => power.choose(1),
                        KeyCode::Esc => power.escape(),
                        KeyCode::Enter => {
                            if let Some(action) = power.enter() {
                                // Logged before the request: systemd may stop
                                // the login before systemctl's reply arrives.
                                info(action.logged());
                                terminal.backend_mut().drain_input()?;
                                power_requests
                                    .try_send(action)
                                    .map_err(|_| "power queue unavailable")?;
                            }
                        }
                        _ => {}
                    }
                    if !power.open {
                        terminal.backend_mut().drain_input()?;
                        repaint(&mut terminal);
                    }
                    continue;
                }
                if keyboard.open {
                    if key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL)
                    {
                        return Err("keyboard recovery interrupted");
                    }
                    let command = match key.code {
                        KeyCode::Up => {
                            keyboard.choose(-1);
                            None
                        }
                        KeyCode::Down => {
                            keyboard.choose(1);
                            None
                        }
                        KeyCode::Enter => keyboard.enter(Instant::now()),
                        KeyCode::Esc => keyboard.escape(),
                        _ => None,
                    };
                    if let Some(command) = command {
                        terminal.backend_mut().drain_input()?;
                        keyboard_requests
                            .try_send(command)
                            .map_err(|_| "keyboard queue unavailable")?;
                    }
                    if !keyboard.open {
                        terminal.backend_mut().drain_input()?;
                        conversation.clear();
                        form.reset();
                        conversation.notice = keyboard.notice;
                        repaint(&mut terminal);
                    }
                    continue;
                }
                if key.code == KeyCode::F(1) && conversation.phase == Phase::Username {
                    // Nothing typed so far survives the menu, as with F2.
                    conversation.clear();
                    form.reset();
                    power.open();
                    terminal.backend_mut().drain_input()?;
                    repaint(&mut terminal);
                    continue;
                }
                if key.code == KeyCode::F(2) && conversation.open_keyboard(&mut keyboard) {
                    form.reset();
                    terminal.backend_mut().drain_input()?;
                    repaint(&mut terminal);
                    continue;
                }
                if key.code == KeyCode::Esc
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))
                {
                    if conversation.phase == Phase::Username {
                        // No login has started, so there is nothing to cancel: clear the form
                        // instead of exiting for greetd to restart the screen.
                        conversation.clear();
                        form.reset();
                        terminal.backend_mut().drain_input()?;
                        repaint(&mut terminal);
                        continue;
                    }
                    if let Some(request) = conversation.cancel() {
                        requests
                            .try_send(request)
                            .map_err(|_| "login request queue unavailable")?;
                    } else {
                        return Err("login cancelled");
                    } // pending request: close socket, let greetd reset
                    continue;
                }
                if matches!(conversation.phase, Phase::Waiting(_)) {
                    continue;
                }
                if conversation.phase == Phase::Username {
                    if form.key(key) == Action::Submit {
                        let request = conversation.begin(
                            form.username.text(),
                            form.password.text(),
                            form.session(),
                        );
                        form.password.clear();
                        match request {
                            Some(request) => requests
                                .try_send(request)
                                .map_err(|_| "login request queue unavailable")?,
                            None => form.reset(),
                        }
                    }
                    continue;
                }
                // A question from PAM the form did not answer.
                match key.code {
                    KeyCode::Enter => {
                        if let Some(request) = conversation.submit() {
                            requests
                                .try_send(request)
                                .map_err(|_| "login request queue unavailable")?;
                        }
                    }
                    KeyCode::Backspace => conversation.backspace(),
                    KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        conversation.clear()
                    }
                    KeyCode::Char(c)
                        if !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        conversation.type_char(c)
                    }
                    _ => {}
                }
            }
        })();
        let _ = interrupt.shutdown(Shutdown::Both);
        drop(requests);
        drop(completed);
        drop(keyboard_requests);
        drop(keyboard_completed);
        drop(power_requests);
        drop(power_completed);
        worker.join().map_err(|_| "login worker failed")?;
        result
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn mark_ready_at_writes_regular_file_and_refuses_symlinks_and_relative_paths() {
            let dir = std::env::temp_dir()
                .join(format!("wros-greeter-ready-test-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();

            let regular = dir.join("ready");
            super::mark_ready_at(&regular);
            assert!(regular.is_file());

            let target = dir.join("target");
            let link = dir.join("link");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            super::mark_ready_at(&link);
            assert!(!target.exists(), "must not follow symlinks");

            super::mark_ready_at(std::path::Path::new("relative-ready-file"));
            assert!(!std::path::Path::new("relative-ready-file").exists());

            let _ = std::fs::remove_dir_all(&dir);
        }

        use super::*;
        use ratatui::{
            Terminal,
            backend::{Backend, TestBackend},
            crossterm::event::KeyEvent,
        };

        #[test]
        fn idle_console_wipe_recovers_without_input_and_keeps_secrets_hidden() {
            let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
            let conversation = Conversation::default();
            let mut form = Form::new(vec![], false);
            for c in "writer".chars() {
                let _ = form.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            }
            let _ = form.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
            for c in "synthetic-secret".chars() {
                let _ = form.key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
            }
            let draw =
                |frame: &mut ratatui::Frame| wros_greeter::render(frame, &conversation, &form);
            terminal.draw(draw).unwrap();
            let expected = terminal.backend().buffer().clone();
            // Independent console output clears the actual device, not its
            // cached previous frame. Ordinary diff rendering cannot recover it.
            terminal.backend_mut().clear().unwrap();
            terminal.draw(draw).unwrap();
            let text = |terminal: &Terminal<TestBackend>| {
                terminal
                    .backend()
                    .buffer()
                    .content
                    .iter()
                    .map(|c| c.symbol())
                    .collect::<String>()
            };
            assert!(!text(&terminal).contains("Local account"));
            let start = Instant::now();
            let mut last = start;
            refresh(&mut terminal, &mut last, start + Duration::from_secs(1));
            terminal.draw(draw).unwrap();
            let recovered = text(&terminal);
            assert_eq!(terminal.backend().buffer(), &expected);
            assert!(recovered.contains("Local account") && recovered.contains("[hidden]"));
            assert!(!recovered.contains("synthetic-secret"));
        }
    }
}
