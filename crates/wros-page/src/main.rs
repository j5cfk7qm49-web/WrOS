//! `wros-page`: started by the app for the page view, and spoken to over its
//! standard input. It reads its fonts, then gives up every way to open files or
//! reach the network. See `src/page_worker/` for the other side.

#[cfg(target_os = "linux")]
mod engine;
#[cfg(target_os = "linux")]
#[allow(dead_code)] // The app uses the other half.
#[path = "../../../src/page_worker/protocol.rs"]
mod protocol;
#[cfg(target_os = "linux")]
mod sandbox;
#[cfg(target_os = "linux")]
mod serve;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    match serve::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("The page view is part of WrOS on Linux.");
}
