//! The writing session's Wayland lock. Only one live, current PAM success can unlock.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod logind;
#[cfg(target_os = "linux")]
mod pam;
#[cfg(target_os = "linux")]
mod proof;

#[cfg(target_os = "linux")]
fn main() {
    // Never print panic payloads or errors containing input.
    std::panic::set_hook(Box::new(|_| {}));
    let code = linux::run().unwrap_or_else(|_| {
        linux::log(c"wros-wayland-locker: initialization failed");
        1
    });
    std::process::exit(code);
}

#[cfg(not(target_os = "linux"))]
fn main() {
    std::process::exit(1);
}
