//! Private bitmap decoder used over pipes by Grimoire on Linux.

#[cfg(target_os = "linux")]
#[path = "../epub_image/protocol.rs"]
mod protocol;
#[cfg(target_os = "linux")]
#[path = "../epub_image/worker.rs"]
mod worker;

#[cfg(target_os = "linux")]
fn main() {
    let code = i32::from(worker::worker().is_err());
    // The protocol writes through unbuffered descriptors. Exit inside the
    // syscall filter without running general-purpose runtime shutdown hooks.
    unsafe { libc::_exit(code) }
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::FAILURE
}
