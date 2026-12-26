//! Saving on the way out when something other than Ctrl-Q ends the session.
//!
//! Closing the terminal window sends SIGHUP; a logout or `kill` sends SIGTERM.
//! Left alone, either ends the process on the spot and takes every unsaved
//! word with it. Here they only raise a flag. The event loop sees it, saves,
//! and exits properly. After a closed window there is time for a last Drive
//! sync; told to stop, WrOS goes at once.
//!
//! Windows is harsher: when the console window closes, the process is ended as
//! soon as the handler returns. So the handler waits — up to the few seconds
//! Windows allows — for the event loop to report that it has saved.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};

static STOP: LazyLock<Arc<AtomicBool>> = LazyLock::new(Arc::default);
static CLOSED: LazyLock<Arc<AtomicBool>> = LazyLock::new(Arc::default);
static SAVED: AtomicBool = AtomicBool::new(false);

/// Has the outside world asked us to go?
pub fn requested() -> bool {
    told_to_stop() || CLOSED.load(Ordering::SeqCst)
}

/// Asked to go at once, whether or not the window closed first.
pub fn told_to_stop() -> bool {
    STOP.load(Ordering::SeqCst)
}

/// Tell a waiting handler that everything that could be saved has been.
pub fn done() {
    SAVED.store(true, Ordering::SeqCst);
}

#[cfg(unix)]
pub fn install() {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    for (signal, flag) in [(SIGHUP, &CLOSED), (SIGTERM, &STOP), (SIGINT, &STOP)] {
        let _ = signal_hook::flag::register(signal, Arc::clone(flag));
    }
}

#[cfg(windows)]
pub fn install() {
    use windows_sys::Win32::System::Console::{
        CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
        SetConsoleCtrlHandler,
    };

    unsafe extern "system" fn handler(kind: u32) -> windows_sys::core::BOOL {
        match kind {
            CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
            | CTRL_SHUTDOWN_EVENT => {
                STOP.store(true, Ordering::SeqCst);
                if kind != CTRL_C_EVENT && kind != CTRL_BREAK_EVENT {
                    // Returning lets Windows end the process, so hold on until
                    // the loop has saved, within the grace period it gives us.
                    for _ in 0..90 {
                        if SAVED.load(Ordering::SeqCst) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                }
                1
            }
            _ => 0,
        }
    }

    unsafe {
        SetConsoleCtrlHandler(Some(handler), 1);
    }
}

#[cfg(not(any(unix, windows)))]
pub fn install() {}
