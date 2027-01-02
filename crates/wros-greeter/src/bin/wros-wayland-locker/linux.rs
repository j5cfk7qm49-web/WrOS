use super::{logind::Logind, pam, proof};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::{
    ffi::CString,
    fs::OpenOptions,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::{fs::OpenOptionsExt, net::UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, ExitStatus},
    time::{Duration, Instant},
};
use wros_greeter::{
    form::{Action, Form},
    local_time, render_lock,
};
use wros_shell::{clock::Time, grimoire_theme};
use wros_wayland::{
    Modifiers,
    lock::{LockInput, LockPresenter, Phase},
};

const HEARTBEAT: Duration = Duration::from_secs(1);
const PAM_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_FILE: usize = 64 * 1024;

struct Entry {
    form: Form,
    keyboard: String,
    notice: &'static str,
    submit: bool,
    checking: bool,
    invalidated: bool,
    dirty: bool,
}

impl Entry {
    fn new(user: &str) -> Self {
        Self {
            form: Form::locked(user),
            keyboard: String::new(),
            notice: "",
            submit: false,
            checking: false,
            invalidated: false,
            dirty: true,
        }
    }

    fn status(&self) -> String {
        if self.notice.is_empty() {
            self.keyboard.clone()
        } else {
            format!("{}  ·  {}", self.notice, self.keyboard)
        }
    }
}

impl LockInput for Entry {
    fn clear_entry(&mut self) {
        self.form.password.clear();
        self.submit = false;
        self.invalidated = true;
        self.notice = "";
        self.dirty = true;
    }

    fn keyboard_status(&mut self, layout: &str, caps: bool) {
        let layout = match layout {
            "English (US)" => "QWERTY",
            "English (Colemak)" => "Colemak",
            "English (Colemak-DH)" => "Colemak-DH",
            "English (Colemak-DH ISO)" => "Colemak-DH ISO",
            "" => "Waiting for keyboard",
            other => other,
        };
        let layout: String = layout
            .chars()
            .filter(|c| !c.is_control())
            .take(56)
            .collect();
        let caps = if caps { " · Caps Lock on" } else { "" };
        let status = format!("Keyboard: {layout}{caps}");
        if self.keyboard != status {
            self.keyboard = status;
            self.dirty = true;
        }
    }

    fn key(&mut self, sym: u32, text: &str, mods: Modifiers) {
        if self.submit || self.checking || mods.logo {
            return;
        }
        let was_empty = self.form.password.is_empty();
        let code = match sym {
            0xff0d | 0xff8d => KeyCode::Enter,
            0xff1b => {
                self.clear_entry();
                return;
            }
            0xff08 => KeyCode::Backspace,
            0xffff => KeyCode::Delete,
            0xff50 => KeyCode::Home,
            0xff51 => KeyCode::Left,
            0xff53 => KeyCode::Right,
            0xff57 => KeyCode::End,
            0x75 | 0x55 if mods.ctrl => KeyCode::Char('u'),
            _ if !mods.ctrl && !mods.alt => {
                self.form.password.insert_text(text);
                self.dirty |= was_empty != self.form.password.is_empty();
                return;
            }
            _ => return,
        };
        let ctrl = if mods.ctrl {
            KeyModifiers::CONTROL
        } else {
            KeyModifiers::NONE
        };
        if self.form.key(KeyEvent::new(code, ctrl)) == Action::Submit {
            self.submit = true;
            // This submit happened after the last in-dispatch focus or layout invalidation.
            self.invalidated = false;
        }
        self.dirty |= was_empty != self.form.password.is_empty();
    }
}

struct Attempt {
    child: Child,
    deadline: Instant,
    canceled: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Checking,
    Accepted,
    Rejected,
    Canceled,
}

fn verdict(status: Option<ExitStatus>, canceled: bool) -> io::Result<Verdict> {
    match status {
        None => Ok(Verdict::Checking),
        Some(_) if canceled => Ok(Verdict::Canceled),
        Some(status) => match status.code() {
            Some(0) => Ok(Verdict::Accepted),
            Some(pam::REJECTED) => Ok(Verdict::Rejected),
            _ => Err(io::Error::other(format!("PAM worker exited with {status}"))),
        },
    }
}

impl Attempt {
    fn cancel(&mut self) -> io::Result<()> {
        if !self.canceled {
            self.canceled = true;
            self.child.kill()?;
        }
        Ok(())
    }

    fn poll(&mut self, now: Instant) -> io::Result<Verdict> {
        if now >= self.deadline {
            log(c"wros-wayland-locker: PAM worker timed out");
            self.cancel()?;
            return Err(io::Error::new(io::ErrorKind::TimedOut, "PAM timed out"));
        }
        verdict(self.child.try_wait()?, self.canceled)
    }
}

struct Locker {
    presenter: LockPresenter<Entry>,
    logind: Logind,
    control: UnixStream,
    listener: proof::Listener,
    challenge: Option<proof::Challenge>,
    attempt: Option<Attempt>,
    serial: u64,
    heartbeat: Option<u64>,
    next_heartbeat: Instant,
    suspend_query: bool,
    suspend_sync: Option<u64>,
}

fn step<T>(name: &'static str, result: io::Result<T>) -> Result<T, &'static str> {
    result.map_err(|_| name)
}

impl Locker {
    fn sync(&mut self) -> u64 {
        self.serial += 1;
        self.presenter.sync(self.serial);
        self.serial
    }

    fn invalidate_input(&mut self) -> io::Result<()> {
        self.presenter.input().clear_entry();
        self.presenter.set_accepting_input(false);
        if let Some(attempt) = &mut self.attempt {
            attempt.cancel()?;
        }
        let serial = self.sync();
        self.presenter.block_input_until_sync(serial);
        Ok(())
    }

    fn refresh_sleep(&mut self) -> io::Result<()> {
        if self.logind.refresh()? {
            self.invalidate_input()?;
        }
        Ok(())
    }

    fn dispatch(&mut self) -> io::Result<()> {
        self.presenter.set_accepting_input(!self.logind.preparing());
        self.presenter.dispatch().inspect_err(|error| {
            if error.kind() == io::ErrorKind::BrokenPipe {
                let _ = self.control.write_all(b"D");
            }
        })
    }

    fn sleep_challenge(&mut self) -> io::Result<()> {
        if let Some(mut challenge) = self.challenge.take() {
            if challenge.expired() {
                return Ok(());
            }
            if let Some((serial, epoch)) = challenge.sync {
                if self.logind.epoch() != epoch {
                    return Ok(());
                }
                if self.presenter.completed_sync() >= serial && self.attempt.is_none() {
                    self.refresh_sleep()?;
                    if self.logind.epoch() == epoch
                        && self.logind.preparing()
                        && self.presenter.phase() == Phase::Locked
                        && !challenge.expired()
                    {
                        challenge.confirm();
                    }
                    return Ok(());
                }
            } else {
                match challenge.read_nonce() {
                    Ok(true) => {
                        self.refresh_sleep()?;
                        if !self.logind.preparing() || self.presenter.phase() != Phase::Locked {
                            return Ok(());
                        }
                        self.invalidate_input()?;
                        challenge.sync = Some((self.sync(), self.logind.epoch()));
                    }
                    Ok(false) => {}
                    Err(_) => return Ok(()),
                }
            }
            self.challenge = Some(challenge);
        } else {
            self.challenge = self.listener.accept(self.presenter.as_fd())?;
        }
        Ok(())
    }

    fn authentication(&mut self, user: &str) -> Result<(), &'static str> {
        if std::mem::take(&mut self.presenter.input().invalidated)
            && let Some(attempt) = &mut self.attempt
        {
            step("cancel PAM worker", attempt.cancel())?;
        }
        if let Some(attempt) = &mut self.attempt {
            let result = step("poll PAM worker", attempt.poll(Instant::now()))?;
            if result == Verdict::Checking {
                return Ok(());
            }
            self.attempt = None;
            self.presenter.input().dirty = true;
            match result {
                Verdict::Accepted => {
                    step("recheck sleep after PAM", self.refresh_sleep())?;
                    // Focus and layout can change while the logind call is in flight.
                    step("dispatch Wayland after PAM", self.dispatch())?;
                    if !self.logind.preparing()
                        && !self.presenter.input().invalidated
                        && self.presenter.can_unlock()
                    {
                        step(
                            "notify supervisor before unlock",
                            self.control.write_all(b"B"),
                        )?;
                        step(
                            "request Wayland unlock",
                            self.presenter.unlock_after_authentication(),
                        )?;
                    }
                }
                Verdict::Rejected => {
                    self.presenter.input().notice = "Wrong password. Try again.";
                    log(c"wros-wayland-locker: password rejected");
                }
                Verdict::Canceled | Verdict::Checking => {}
            }
            if self.presenter.phase() == Phase::Locked {
                // Ignore keys still in flight from the check, including a canceled check.
                let serial = self.sync();
                self.presenter.block_input_until_sync(serial);
            }
            self.presenter.input().checking = false;
            return Ok(());
        }
        if self.presenter.input().submit {
            step("check sleep before PAM", self.refresh_sleep())?;
            let input_ready = self.presenter.input_ready();
            let entry = self.presenter.input();
            if entry.submit && !self.logind.preparing() && input_ready {
                entry.submit = false;
                entry.checking = true;
                entry.dirty = true;
                entry.notice = "Checking…";
                self.attempt = Some(Attempt {
                    child: step(
                        "start PAM worker",
                        pam::start(user, &mut entry.form.password),
                    )?,
                    deadline: Instant::now() + PAM_TIMEOUT,
                    canceled: false,
                });
                log(c"wros-wayland-locker: checking password");
            }
        }
        Ok(())
    }

    fn service_control(&mut self) -> io::Result<()> {
        let mut request = [0; 1];
        match self.control.read(&mut request) {
            Ok(1) if request == *b"R" => self.suspend_query = true,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
            Ok(0) => return Err(io::Error::other("supervisor disconnected")),
            Ok(_) => return Err(io::Error::other("unexpected supervisor request")),
        }
        Ok(())
    }

    fn progress(&mut self) -> io::Result<()> {
        let done = self.presenter.completed_sync();
        if self.heartbeat.is_some_and(|serial| done >= serial) {
            self.heartbeat = None;
            self.control.write_all(b"H")?;
        }
        if self.heartbeat.is_none() && Instant::now() >= self.next_heartbeat {
            self.heartbeat = Some(self.sync());
            self.next_heartbeat = Instant::now() + HEARTBEAT;
        }
        if self.presenter.phase() == Phase::Locked {
            if self.suspend_sync.is_some_and(|serial| done >= serial) {
                self.suspend_sync = None;
                self.control.write_all(b"R")?;
            }
            if self.suspend_query && self.suspend_sync.is_none() {
                self.suspend_query = false;
                self.suspend_sync = Some(self.sync());
            }
        }
        Ok(())
    }

    fn run(&mut self, user: &str, home: &Path) -> Result<(), &'static str> {
        let mut palette = None;
        let mut clock: Option<Time> = None;
        let mut reported_locked = false;
        let mut reported_paint = false;
        loop {
            step("read supervisor control", self.service_control())?;
            if step("process logind events", self.logind.events())? {
                step("invalidate input for sleep", self.invalidate_input())?;
            }
            let dispatch_step = if self.presenter.phase() == Phase::Unlocking {
                "wait for Wayland unlock confirmation"
            } else {
                "dispatch Wayland"
            };
            step(dispatch_step, self.dispatch())?;
            match self.presenter.phase() {
                Phase::Failed => {
                    return step(
                        "check Wayland lock state",
                        Err(io::Error::other("compositor refused or ended the lock")),
                    );
                }
                Phase::Locked if !reported_locked => {
                    step("report compositor lock", self.control.write_all(b"L"))?;
                    reported_locked = true;
                    log(c"wros-wayland-locker: compositor locked");
                }
                Phase::Unlocked => {
                    step("report compositor unlock", self.control.write_all(b"U"))?;
                    log(c"wros-wayland-locker: compositor confirmed unlock");
                    return Ok(());
                }
                _ => {}
            }
            step("service sleep proof", self.sleep_challenge())?;
            step("report lock progress", self.progress())?;
            self.authentication(user)?;
            self.presenter.repeat_edit();
            if self.presenter.requested() && palette.is_none() {
                // The lock request and initial surface creation are on the wire before theme I/O.
                step("flush initial Wayland requests", self.presenter.flush())?;
                palette = Some(load_theme(home));
            }
            if let Some(palette) = &palette {
                let now = local_time();
                if std::mem::take(&mut self.presenter.input().dirty) || now != clock {
                    self.presenter.redraw();
                    clock = now;
                }
                let painted = step(
                    "paint lock forms",
                    self.presenter.paint(|frame, entry| {
                        render_lock(frame, &entry.form, palette, clock, &entry.status());
                    }),
                )?;
                if painted != 0 && !reported_paint {
                    log(c"wros-wayland-locker: first form committed");
                    reported_paint = true;
                }
            }
            step("flush Wayland requests", self.presenter.flush())?;
            step("wait for locker events", self.wait())?;
        }
    }

    fn wait(&self) -> io::Result<()> {
        let fds = [
            Some(self.presenter.as_fd()),
            Some(self.logind.fd()?),
            Some(self.control.as_fd()),
            self.challenge
                .as_ref()
                .map_or(Some(self.listener.fd()), proof::Challenge::waiting_fd),
        ];
        let mut poll = fds.map(|fd| libc::pollfd {
            fd: fd.map_or(-1, |fd| fd.as_raw_fd()),
            events: libc::POLLIN,
            revents: 0,
        });
        let timeout = if self.attempt.is_some() || self.challenge.is_some() {
            25
        } else {
            1000
        };
        let timeout = self
            .presenter
            .repeat_timeout()
            .into_iter()
            .chain(self.presenter.paint_timeout())
            .min()
            .map_or(timeout, |wait| {
                (wait.as_nanos().div_ceil(1_000_000)).min(timeout as u128) as i32
            });
        if unsafe { libc::poll(poll.as_mut_ptr(), poll.len() as libc::nfds_t, timeout) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        Ok(())
    }
}

pub fn log(message: &std::ffi::CStr) {
    unsafe { libc::syslog(libc::LOG_INFO, c"%s".as_ptr(), message.as_ptr()) };
}

fn read_config(path: &Path) -> io::Result<String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("configuration is not a file"));
    }
    let mut text = String::new();
    file.take((MAX_FILE + 1) as u64).read_to_string(&mut text)?;
    if text.len() > MAX_FILE {
        return Err(io::Error::other("configuration exceeds size limit"));
    }
    Ok(text)
}

fn load_theme(home: &Path) -> grimoire_theme::Theme {
    let path = home.join(".config/grimoire/theme.toml");
    read_config(&path).map_or_else(
        |_| grimoire_theme::default_theme(),
        |text| grimoire_theme::from_config(&text),
    )
}

fn account(uid: u32) -> io::Result<(String, PathBuf)> {
    let passwd = read_config(Path::new("/etc/passwd"))?;
    let mut matches = passwd.lines().filter_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        if name.is_empty() || fields.nth(1)?.parse::<u32>().ok()? != uid {
            return None;
        }
        let home = PathBuf::from(fields.nth(2)?);
        home.is_absolute().then(|| (name.to_owned(), home))
    });
    let account = matches
        .next()
        .ok_or_else(|| io::Error::other("writer has no local account"))?;
    if matches.next().is_some() {
        return Err(io::Error::other("writer UID is ambiguous"));
    }
    Ok(account)
}

/// The supervisor passes these exact three descriptor slots in argv. Set close-on-exec
/// before opening any other resources. Keep the lease alive even if the owner is killed.
fn inherited_fds(args: &[String]) -> io::Result<(UnixStream, UnixStream, OwnedFd)> {
    let mut parsed = args
        .iter()
        .map(|arg| arg.parse::<RawFd>().ok().filter(|fd| *fd >= 3));
    let (Some(Some(wayland)), Some(Some(control)), Some(Some(lease))) =
        (parsed.next(), parsed.next(), parsed.next())
    else {
        return Err(io::Error::other("invalid locker descriptors"));
    };
    if args.len() != 3 || wayland == control || wayland == lease || control == lease {
        return Err(io::Error::other("invalid locker descriptors"));
    }
    for fd in [wayland, control, lease] {
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(unsafe {
        (
            UnixStream::from_raw_fd(wayland),
            UnixStream::from_raw_fd(control),
            OwnedFd::from_raw_fd(lease),
        )
    })
}

pub fn run() -> io::Result<i32> {
    let uid = unsafe { libc::geteuid() };
    if uid == 0
        || uid != unsafe { libc::getuid() }
        || unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) } < 0
    {
        return Err(io::Error::other(
            "locker requires a non-root local account and no dumps",
        ));
    }
    unsafe { libc::umask(0o077) };
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [flag, user] = args.as_slice()
        && flag == "--pam"
    {
        let user = CString::new(user.as_str())?;
        // The unprivileged binary has no right to verify any other account.
        if user.as_bytes() != account(uid)?.0.as_bytes() {
            return Err(io::Error::other("PAM account changed"));
        }
        return pam::worker(&user);
    }
    let (wayland, control, _lease) = inherited_fds(&args)?;
    control.set_nonblocking(true)?;
    let (user, home) = account(uid)?;
    let presenter = LockPresenter::connect(wayland, Entry::new(&user))?;
    presenter.flush()?;
    let mut locker = Locker {
        presenter,
        logind: Logind::connect().inspect_err(|_| {
            log(c"wros-wayland-locker: could not connect to the system bus or initialize logind");
        })?,
        control,
        listener: proof::Listener::bind(uid)?,
        challenge: None,
        attempt: None,
        serial: 0,
        heartbeat: None,
        next_heartbeat: Instant::now(),
        suspend_query: false,
        suspend_sync: None,
    };
    match locker.run(&user, &home) {
        Ok(()) => Ok(0),
        Err(step) => {
            // Only log the fixed operation name. Errors can contain input or proof data.
            let message = format!("wros-wayland-locker: attempt failed: {step}");
            if let Ok(message) = CString::new(message) {
                log(&message);
            } else {
                log(c"wros-wayland-locker: attempt failed: invalid diagnostic text");
            }
            Ok(1)
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};
    use std::{
        os::unix::process::ExitStatusExt,
        process::{Command, Stdio},
    };

    fn draw(entry: &Entry, cols: u16, rows: u16) -> Terminal<TestBackend> {
        let theme = grimoire_theme::default_theme();
        let mut terminal = Terminal::new(TestBackend::new(cols, rows)).unwrap();
        terminal
            .draw(|frame| {
                render_lock(
                    frame,
                    &entry.form,
                    &theme,
                    Time::new(14, 32),
                    &entry.status(),
                );
            })
            .unwrap();
        terminal
    }

    fn rows(terminal: &Terminal<TestBackend>) -> Vec<String> {
        let buffer = terminal.backend().buffer();
        buffer
            .content()
            .chunks(usize::from(buffer.area.width))
            .map(|row| row.iter().map(ratatui::buffer::Cell::symbol).collect())
            .collect()
    }

    #[test]
    fn full_screen_draws_the_fixed_account_theme_clock_and_constant_mask() {
        let mut entry = Entry::new("writer");
        entry.keyboard_status("English (Colemak)", true);
        entry.key(0, "one", Modifiers::default());
        let first = draw(&entry, 170, 48);
        entry.key(0, " more secret text", Modifiers::default());
        let second = draw(&entry, 170, 48);
        assert_eq!(first.backend().buffer(), second.backend().buffer());
        assert_eq!(entry.form.focus, wros_greeter::form::Focus::Password);
        assert!(entry.form.switcher.is_none());
        let lines = rows(&first);
        let scene = lines.join("\n");
        for text in [
            "WrOS · Locked",
            "writer",
            "Local account",
            "Password",
            "[hidden]",
            "Keyboard: Colemak · Caps Lock on",
        ] {
            assert!(scene.contains(text), "missing {text}");
        }
        assert!(!scene.contains("more secret text"));
        assert!(lines[5..12].iter().any(|row| row.contains('█')));
        let buffer = first.backend().buffer();
        assert_eq!(buffer[(2, 17)].fg, grimoire_theme::default_theme().accent);
    }

    #[test]
    fn small_output_keeps_title_password_and_layout_visible() {
        let mut entry = Entry::new("writer");
        entry.keyboard_status("English (Colemak)", true);
        let scene = rows(&draw(&entry, 44, 19)).join("\n");
        for text in [
            "WrOS · Locked",
            "Password",
            "Keyboard: Colemak · Caps Lock on",
        ] {
            assert!(scene.contains(text), "missing {text}");
        }
    }

    #[test]
    fn focus_sleep_and_escape_wipe_entry_and_only_one_submit_is_queued() {
        let mut entry = Entry::new("writer");
        let modifiers = Modifiers::default();
        entry.key(0, "sëcret", modifiers);
        entry.key(0xff08, "", modifiers);
        assert_eq!(entry.form.password.text(), "sëcre");
        entry.key(0xff0d, "", modifiers);
        entry.key(0, "dropped", modifiers);
        assert!(entry.submit);
        assert_eq!(entry.form.password.text(), "sëcre");
        entry.clear_entry(); // keyboard focus or group changed, or logind began sleeping
        assert!(entry.invalidated);
        assert!(!entry.submit);
        assert!(entry.form.password.is_empty());
        entry.checking = true;
        entry.key(0, "dropped", modifiers);
        entry.key(0xff0d, "", modifiers);
        assert!(!entry.submit);
        assert!(entry.form.password.is_empty());
        entry.checking = false;
        entry.key(0, "new entry", modifiers);
        entry.key(0xff1b, "", modifiers);
        assert!(entry.form.password.is_empty());
    }

    #[test]
    fn ctrl_u_clears_the_password_with_caps_lock_on_or_off() {
        let mut entry = Entry::new("writer");
        let ctrl = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };
        for (caps, sym, text) in [(false, 0x75, "u"), (true, 0x55, "U")] {
            entry.keyboard_status("English (US)", caps);
            entry.key(sym, text, Modifiers::default());
            assert_eq!(entry.form.password.text(), text);
            entry.key(sym, "\u{15}", ctrl);
            assert!(entry.form.password.is_empty());
        }
    }

    #[test]
    fn pam_can_reject_then_accept_but_a_canceled_attempt_has_no_success() {
        assert_eq!(verdict(None, false).unwrap(), Verdict::Checking);
        assert_eq!(
            verdict(Some(ExitStatus::from_raw(pam::REJECTED << 8)), false).unwrap(),
            Verdict::Rejected
        );
        assert_eq!(
            verdict(Some(ExitStatus::from_raw(0)), false).unwrap(),
            Verdict::Accepted
        );
        assert_eq!(
            verdict(Some(ExitStatus::from_raw(0)), true).unwrap(),
            Verdict::Canceled
        );
        assert!(verdict(Some(ExitStatus::from_raw(libc::SIGKILL)), false).is_err());
    }

    #[test]
    fn a_worker_still_waiting_at_the_deadline_is_killed() {
        // A pipe holds the test worker until we cancel the attempt.
        let child = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let start = Instant::now();
        let mut attempt = Attempt {
            child,
            deadline: start + PAM_TIMEOUT,
            canceled: false,
        };
        assert_eq!(attempt.poll(start).unwrap(), Verdict::Checking);
        assert_eq!(
            attempt.poll(start + PAM_TIMEOUT).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(attempt.child.wait().unwrap().signal(), Some(libc::SIGKILL));
    }
}
