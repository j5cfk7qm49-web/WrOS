//! One PAM transaction in an unprivileged process. The tty8 conversation is separate.

use std::{
    ffi::{CStr, c_char, c_int, c_void},
    fs::File,
    io::{self, Read, Write},
    os::{fd::FromRawFd, unix::process::CommandExt},
    process::{Child, Command, Stdio},
    ptr,
};
use wros_greeter::MAX_INPUT;
use zeroize::{Zeroize, Zeroizing};

const SUCCESS: c_int = 0;
const BUF_ERR: c_int = 5;
const CONV_ERR: c_int = 19;
const PAM_TTY: c_int = 3;
const PROMPT_ECHO_OFF: c_int = 1;
const ERROR_MSG: c_int = 3;
const TEXT_INFO: c_int = 4;

pub const REJECTED: i32 = 2;

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}

#[repr(C)]
struct Conversation {
    converse: extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int,
    data: *mut c_void,
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(
        service: *const c_char,
        user: *const c_char,
        conv: *const Conversation,
        handle: *mut *mut c_void,
    ) -> c_int;
    fn pam_set_item(handle: *mut c_void, item: c_int, value: *const c_void) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
}

struct Secret<'a> {
    bytes: &'a mut [u8],
    given: bool,
}

extern "C" fn converse(
    count: c_int,
    messages: *mut *const Message,
    responses: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    if !(1..=32).contains(&count) || messages.is_null() || responses.is_null() || data.is_null() {
        return CONV_ERR;
    }
    let secret = unsafe { &mut *data.cast::<Secret<'_>>() };
    let messages = unsafe { std::slice::from_raw_parts(messages, count as usize) };
    // Validate the whole message array before making any PAM-owned copies. Only one hidden
    // prompt may be answered during the transaction. Notices require empty replies.
    let mut prompt = None;
    for (index, &message) in messages.iter().enumerate() {
        let Some(message) = (unsafe { message.as_ref() }) else {
            return CONV_ERR;
        };
        match message.style {
            PROMPT_ECHO_OFF if prompt.is_none() && !secret.given => prompt = Some(index),
            ERROR_MSG | TEXT_INFO => {}
            _ => return CONV_ERR,
        }
    }
    let replies = unsafe { libc::calloc(messages.len(), size_of::<Response>()) }.cast::<Response>();
    if replies.is_null() {
        return BUF_ERR;
    }
    if let Some(index) = prompt {
        let text = unsafe { libc::malloc(secret.bytes.len() + 1) }.cast::<u8>();
        if text.is_null() {
            unsafe { libc::free(replies.cast()) };
            return BUF_ERR;
        }
        unsafe {
            ptr::copy_nonoverlapping(secret.bytes.as_ptr(), text, secret.bytes.len());
            *text.add(secret.bytes.len()) = 0;
            (*replies.add(index)).text = text.cast();
        }
        secret.bytes.zeroize();
        secret.given = true;
    }
    // Linux-PAM clears and frees the successful response array.
    unsafe { *responses = replies };
    SUCCESS
}

fn authenticate(user: &CStr, bytes: &mut [u8]) -> i32 {
    let mut secret = Secret {
        bytes,
        given: false,
    };
    let conv = Conversation {
        converse,
        data: (&raw mut secret).cast(),
    };
    let mut handle = ptr::null_mut();
    let started = unsafe {
        pam_start(
            c"wros-wayland-locker".as_ptr(),
            user.as_ptr(),
            &conv,
            &mut handle,
        )
    };
    let mut status = started;
    if started == SUCCESS {
        status = unsafe { pam_set_item(handle, PAM_TTY, c"wayland".as_ptr().cast()) };
        if status == SUCCESS {
            status = unsafe { pam_authenticate(handle, 0) };
        }
    }
    if !handle.is_null() && unsafe { pam_end(handle, status) } != SUCCESS {
        return 1;
    }
    match status {
        SUCCESS => 0,
        // PAM_AUTH_ERR, PAM_USER_UNKNOWN and PAM_MAXTRIES. PAM has already waited.
        7 | 10 | 11 => REJECTED,
        _ => 1,
    }
}

pub fn worker(user: &CStr) -> io::Result<i32> {
    // Read directly from the inherited pipe. Stdin's buffered reader would retain a copy.
    let mut input = unsafe { File::from_raw_fd(libc::STDIN_FILENO) };
    let mut bytes = Zeroizing::new([0u8; MAX_INPUT + 1]);
    let mut length = 0;
    while length < bytes.len() {
        let read = input.read(&mut bytes[length..])?;
        if read == 0 {
            break;
        }
        length += read;
    }
    drop(input);
    if length > MAX_INPUT || bytes[..length].contains(&0) {
        return Err(io::Error::other("invalid PAM input"));
    }
    Ok(authenticate(user, &mut bytes[..length]))
}

pub fn start(user: &str, field: &mut wros_greeter::form::Field) -> io::Result<Child> {
    let parent = unsafe { libc::getpid() };
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["--pam", user])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The secret is bounded by MAX_INPUT, below the minimum Linux pipe capacity.
    // All non-stdio descriptors close even if the environment supplied another descriptor.
    unsafe {
        command.pre_exec(move || {
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) < 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0
            {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::other("locker exited before PAM started"));
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    let result = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("PAM pipe missing"))
        .and_then(|mut pipe| pipe.write_all(field.text().as_bytes()));
    field.clear();
    if let Err(error) = result {
        // The supervisor reaps the whole attempt on a channel failure.
        let _ = child.kill();
        return Err(error);
    }
    Ok(child)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_and_visible_prompts_cannot_copy_a_secret() {
        let mut bytes = *b"secret";
        let mut secret = Secret {
            bytes: &mut bytes,
            given: false,
        };
        let data = (&raw mut secret).cast();
        let hidden = Message {
            style: PROMPT_ECHO_OFF,
            text: c"Password".as_ptr(),
        };
        let visible = Message {
            style: 2,
            text: c"Visible".as_ptr(),
        };
        let mut output = ptr::null_mut();
        let mut messages = [&raw const hidden, &raw const hidden];
        assert_eq!(
            converse(2, messages.as_mut_ptr(), &mut output, data),
            CONV_ERR
        );
        messages[1] = &raw const visible;
        assert_eq!(
            converse(2, messages.as_mut_ptr(), &mut output, data),
            CONV_ERR
        );
        assert!(output.is_null());

        assert_eq!(
            converse(1, messages.as_mut_ptr(), &mut output, data),
            SUCCESS
        );
        assert_eq!(secret.bytes, &[0; 6]);
        unsafe {
            let text = (*output).text;
            assert_eq!(CStr::from_ptr(text).to_bytes(), b"secret");
            std::slice::from_raw_parts_mut(text.cast::<u8>(), 6).zeroize();
            libc::free(text.cast());
            libc::free(output.cast());
        }
        output = ptr::null_mut();
        assert_eq!(
            converse(1, messages.as_mut_ptr(), &mut output, data),
            CONV_ERR
        );
        assert!(output.is_null());
    }
}
