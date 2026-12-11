//! Private PDFium worker used by Grimoire on Linux.

#[cfg(target_os = "linux")]
#[path = "../pdf_reader/protocol.rs"]
#[allow(dead_code)] // Shared with the host, which also decodes the wire fields.
mod protocol;
#[cfg(target_os = "linux")]
#[path = "../pdf_reader/sandbox.rs"]
mod sandbox;
#[cfg(target_os = "linux")]
#[path = "../pdf_reader/worker.rs"]
mod worker;

#[cfg(target_os = "linux")]
fn main() {
    let code = i32::from(worker::run().is_err());
    // The worker writes directly to its socket and has installed a syscall filter.
    unsafe { libc::_exit(code) }
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    std::process::ExitCode::FAILURE
}
