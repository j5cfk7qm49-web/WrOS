//! The system bus authenticates the sender of PrepareForSleep. The property check also
//! covers a locker started or replaced in the middle of a sleep cycle.

use std::{
    ffi::{c_char, c_int, c_void},
    io,
    os::fd::{BorrowedFd, RawFd},
    ptr,
};

type Bus = c_void;
type Slot = c_void;
type Message = c_void;
const SERVICE: &std::ffi::CStr = c"org.freedesktop.login1";
const PATH: &std::ffi::CStr = c"/org/freedesktop/login1";
const MANAGER: &std::ffi::CStr = c"org.freedesktop.login1.Manager";

#[link(name = "systemd")]
unsafe extern "C" {
    fn sd_bus_new(bus: *mut *mut Bus) -> c_int;
    fn sd_bus_set_address(bus: *mut Bus, address: *const c_char) -> c_int;
    fn sd_bus_set_bus_client(bus: *mut Bus, is_client: c_int) -> c_int;
    fn sd_bus_start(bus: *mut Bus) -> c_int;
    fn sd_bus_unref(bus: *mut Bus) -> *mut Bus;
    fn sd_bus_slot_unref(slot: *mut Slot) -> *mut Slot;
    fn sd_bus_get_fd(bus: *mut Bus) -> RawFd;
    fn sd_bus_set_method_call_timeout(bus: *mut Bus, usec: u64) -> c_int;
    fn sd_bus_add_match(
        bus: *mut Bus,
        slot: *mut *mut Slot,
        rule: *const c_char,
        callback: extern "C" fn(*mut Message, *mut c_void, *mut c_void) -> c_int,
        data: *mut c_void,
    ) -> c_int;
    fn sd_bus_get_property_trivial(
        bus: *mut Bus,
        destination: *const c_char,
        path: *const c_char,
        interface: *const c_char,
        member: *const c_char,
        error: *mut c_void,
        kind: c_char,
        value: *mut c_void,
    ) -> c_int;
    fn sd_bus_process(bus: *mut Bus, message: *mut *mut Message) -> c_int;
    fn sd_bus_message_read(message: *mut Message, signature: *const c_char, ...) -> c_int;
}

#[derive(Default)]
struct Signals {
    last: Option<bool>,
    began: bool,
    owner_changed: bool,
}

extern "C" fn prepare(message: *mut Message, data: *mut c_void, _: *mut c_void) -> c_int {
    let signals = unsafe { &mut *data.cast::<Signals>() };
    let mut sleep: c_int = 0;
    let result = unsafe { sd_bus_message_read(message, c"b".as_ptr(), &raw mut sleep) };
    if result > 0 {
        signals.last = Some(sleep != 0);
        signals.began |= sleep != 0;
    }
    result
}

extern "C" fn owner_changed(_: *mut Message, data: *mut c_void, _: *mut c_void) -> c_int {
    unsafe { (*data.cast::<Signals>()).owner_changed = true };
    1
}

pub struct Logind {
    bus: *mut Bus,
    slot: *mut Slot,
    owner_slot: *mut Slot,
    signals: Box<Signals>,
    preparing: bool,
    completion_pending: bool,
    epoch: u64,
}

impl Logind {
    pub fn connect() -> io::Result<Self> {
        let mut logind = Self {
            bus: ptr::null_mut(),
            slot: ptr::null_mut(),
            owner_slot: ptr::null_mut(),
            signals: Box::default(),
            preparing: false,
            completion_pending: false,
            epoch: 0,
        };
        unsafe {
            check(sd_bus_new(&mut logind.bus))?;
            check(sd_bus_set_address(
                logind.bus,
                c"unix:path=/run/dbus/system_bus_socket".as_ptr(),
            ))?;
            check(sd_bus_set_bus_client(logind.bus, 1))?;
            check(sd_bus_set_method_call_timeout(logind.bus, 500_000))?;
            check(sd_bus_start(logind.bus))?;
            check(sd_bus_add_match(
                logind.bus, &mut logind.slot,
                c"type='signal',sender='org.freedesktop.login1',path='/org/freedesktop/login1',interface='org.freedesktop.login1.Manager',member='PrepareForSleep'".as_ptr(),
                prepare, (&raw mut *logind.signals).cast(),
            ))?;
            check(sd_bus_add_match(
                logind.bus, &mut logind.owner_slot,
                c"type='signal',sender='org.freedesktop.DBus',path='/org/freedesktop/DBus',interface='org.freedesktop.DBus',member='NameOwnerChanged',arg0='org.freedesktop.login1'".as_ptr(),
                owner_changed, (&raw mut *logind.signals).cast(),
            ))?;
        }
        logind.refresh()?;
        Ok(logind)
    }

    pub fn fd(&self) -> io::Result<BorrowedFd<'_>> {
        let fd = check(unsafe { sd_bus_get_fd(self.bus) })?;
        Ok(unsafe { BorrowedFd::borrow_raw(fd) })
    }

    pub fn preparing(&self) -> bool {
        self.preparing
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    fn property(&self) -> io::Result<bool> {
        let mut sleep: c_int = 0;
        check(unsafe {
            sd_bus_get_property_trivial(
                self.bus,
                SERVICE.as_ptr(),
                PATH.as_ptr(),
                MANAGER.as_ptr(),
                c"PreparingForSleep".as_ptr(),
                ptr::null_mut(),
                b'b' as c_char,
                (&raw mut sleep).cast(),
            )
        })?;
        Ok(sleep != 0)
    }

    fn process(&mut self) -> io::Result<()> {
        // A busy or disconnected bus may not hold the locker in its dispatch loop.
        for _ in 0..256 {
            let dispatched = check(unsafe { sd_bus_process(self.bus, ptr::null_mut()) })?;
            if self.signals.owner_changed {
                return Err(io::Error::other("logind owner changed"));
            }
            if dispatched == 0 {
                return Ok(());
            }
        }
        Err(io::Error::other("logind signal dispatch did not settle"))
    }

    /// Reports an input invalidation even if a whole sleep cycle went by in one dispatch.
    pub fn events(&mut self) -> io::Result<bool> {
        self.process()?;
        if self.signals.last.is_some() || self.completion_pending {
            self.refresh()
        } else {
            Ok(false)
        }
    }

    /// Recheck before an unlock or proof. Once latched, require the bus's authenticated
    /// completion signal as well as its current property before taking input again.
    pub fn refresh(&mut self) -> io::Result<bool> {
        let before = self.preparing;
        self.process()?;
        let property = self.property()?;
        self.process()?;
        let signals = std::mem::take(self.signals.as_mut());
        if let Some(signal) = signals.last {
            self.completion_pending = !signal;
        }
        self.preparing = sleep_state(before, property, signals.last, self.completion_pending);
        self.completion_pending &= self.preparing;
        let invalidated = before != self.preparing || signals.began;
        self.epoch += u64::from(invalidated);
        Ok(invalidated)
    }
}

fn sleep_state(before: bool, property: bool, signal: Option<bool>, completed: bool) -> bool {
    property || signal == Some(true) || (before && !completed)
}

impl Drop for Logind {
    fn drop(&mut self) {
        unsafe {
            sd_bus_slot_unref(self.slot);
            sd_bus_slot_unref(self.owner_slot);
            sd_bus_unref(self.bus);
        }
    }
}

fn check(result: c_int) -> io::Result<c_int> {
    if result < 0 {
        return Err(io::Error::from_raw_os_error(-result));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::sleep_state;

    #[test]
    fn require_authenticated_completion_after_preparation_began() {
        assert!(sleep_state(false, true, None, false));
        assert!(sleep_state(false, false, Some(true), false));
        assert!(sleep_state(true, false, None, false));
        assert!(sleep_state(true, true, Some(false), true));
        assert!(!sleep_state(true, false, None, true));
    }
}
