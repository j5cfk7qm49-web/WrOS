//! Supervised live-session handoff to the native WrOS encrypted installer.
//!
//! Grimoire never reads target disks or encryption passphrases. It retires its
//! tty1 input reader (`wros_input::Input::pause()`), invokes the root-owned
//! `/usr/libexec/wros-install-session` supervisor via `pkexec`, and resumes the
//! live writing session on `tty1` after the installer completes, is cancelled,
//! or stops with target mounts/swaps/mappers retired.
use anyhow::{Context, Result, bail};
use ratatui::crossterm::{
    cursor::{Hide, MoveTo},
    event::{
        DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    terminal::{Clear, ClearType},
};
use std::{path::Path, process::Command};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Cancelled,
    Stopped,
}

fn outcome(code: Option<i32>) -> Result<Outcome> {
    match code {
        Some(0) => Ok(Outcome::Completed),
        Some(2) => Ok(Outcome::Cancelled),
        Some(3) => Ok(Outcome::Stopped),
        _ => bail!("Installer did not confirm safe target cleanup; writing input remains retired"),
    }
}

fn display_ready(wayland: bool, has_wayland_display: bool, has_console: bool) -> bool {
    if wayland {
        has_wayland_display
    } else {
        has_console
    }
}

pub fn available() -> bool {
    crate::installed_session()
        && display_ready(
            crate::session::wayland(),
            std::env::var_os("WAYLAND_DISPLAY").is_some(),
            console(),
        )
        && unsafe { libc::geteuid() } != 0
        && !Path::new("/etc/wros/VM-DEMO-ONLY").exists()
        && Path::new(wros_sys::paths::LIVE_SESSION_JSON).is_file()
        && (Path::new(wros_sys::paths::LIVE_MEDIUM_SQUASHFS).is_file()
            || Path::new(wros_sys::paths::LIVE_NIXOS_SQUASHFS).is_file())
        && [
            wros_sys::paths::WROS_INSTALL_SESSION,
            wros_sys::paths::WROS_INSTALLER,
            wros_sys::paths::SYSTEMD_RUN,
            wros_sys::paths::CHVT,
            wros_sys::paths::UNSHARE,
        ]
        .iter()
        .all(|path| Path::new(path).is_file())
}

fn console() -> bool {
    (0..=2).all(|fd| {
        let mut info = std::mem::MaybeUninit::<libc::stat>::uninit();
        unsafe {
            libc::isatty(fd) == 1
                && libc::fstat(fd, info.as_mut_ptr()) == 0
                && info.assume_init().st_rdev == libc::makedev(4, 1)
        }
    })
}

fn wayland_handoff(terminal: &mut crate::display::Terminal) -> Result<Outcome> {
    crate::display::suspend(terminal)?;
    let mut child = Command::new(wros_sys::paths::PKEXEC)
        .args([
            "--disable-internal-agent",
            wros_sys::paths::WROS_INSTALL_SESSION,
        ])
        .env_clear()
        .env("PATH", wros_sys::paths::SAFE_PATH)
        .env("LANG", "C.UTF-8")
        .env("TERM", "linux")
        .spawn()
        .context("starting the supervised live installer")?;
    let status = crate::display::wait_for(terminal, &mut child)?;
    let outcome = outcome(status.code())?;
    crate::display::resume(terminal)
        .context("restoring writing display after installer handoff")?;
    Ok(outcome)
}

pub fn handoff(
    terminal: &mut crate::display::Terminal,
    input: &mut Option<wros_input::Input>,
) -> Result<Outcome> {
    if !available() || unsafe { libc::geteuid() } == 0 {
        bail!("Live installer handoff is unavailable in this session");
    }
    if crate::session::wayland() {
        return wayland_handoff(terminal);
    }
    if !console() {
        bail!("Live installer handoff is unavailable in this session");
    }
    let input = input
        .as_mut()
        .context("installer needs the console input reader")?;
    let proof = input
        .pause()
        .context("retiring writing input before starting live installer")?;
    crate::display::suspend(terminal)?;
    let previous_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let status_result = (|| -> Result<std::process::ExitStatus> {
        execute!(
            std::io::stdout(),
            DisableMouseCapture,
            DisableBracketedPaste,
            DisableFocusChange,
            PopKeyboardEnhancementFlags,
            Clear(ClearType::All),
            Clear(ClearType::Purge),
            MoveTo(0, 0),
            Hide,
        )?;
        let status = Command::new(wros_sys::paths::PKEXEC)
            .args([
                "--disable-internal-agent",
                wros_sys::paths::WROS_INSTALL_SESSION,
            ])
            .env_clear()
            .env("PATH", wros_sys::paths::SAFE_PATH)
            .env("LANG", "C.UTF-8")
            .env("TERM", "linux")
            .status()
            .context("starting the supervised live installer")?;
        Ok(status)
    })();
    std::panic::set_hook(previous_hook);
    let status = status_result?;
    let outcome = outcome(status.code())?;
    if unsafe { libc::tcflush(0, libc::TCIFLUSH) } != 0 {
        bail!("Console input could not be cleared after installer handoff");
    }
    *terminal =
        crate::display::init().context("restoring writing display after installer handoff")?;
    terminal.clear()?;
    let _ = execute!(
        std::io::stdout(),
        EnableMouseCapture,
        EnableBracketedPaste,
        EnableFocusChange
    );
    let _ = execute!(
        std::io::stdout(),
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    input
        .resume(proof)
        .context("starting fresh writing input after installer handoff")?;
    crate::display::reclaim(terminal).context("restoring graphical console ownership")?;
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_cleanup_verified_completion_or_cancel_allows_input_to_resume() {
        assert_eq!(outcome(Some(0)).unwrap(), Outcome::Completed);
        assert_eq!(outcome(Some(2)).unwrap(), Outcome::Cancelled);
        assert_eq!(outcome(Some(3)).unwrap(), Outcome::Stopped);
        for code in [None, Some(1), Some(126), Some(127), Some(137)] {
            assert!(outcome(code).is_err());
        }
    }

    #[test]
    fn wayland_display_gate_uses_wayland_display_instead_of_tty1() {
        assert!(display_ready(true, true, false));
        assert!(!display_ready(true, false, true));
        assert!(display_ready(false, false, true));
        assert!(!display_ready(false, true, false));
    }
}
