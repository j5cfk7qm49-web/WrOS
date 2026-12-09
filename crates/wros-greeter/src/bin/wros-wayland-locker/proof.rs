//! The root sleep guard learns the kernel identity of the actual Wayland peer from
//! an SCM_RIGHTS copy of this connection. Only root may request a proof.

use std::{
    fs,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, BorrowedFd},
        unix::net::{UnixListener, UnixStream},
    },
    path::PathBuf,
    time::{Duration, Instant},
};

// The guard starts its 1.5 s budget before connecting. Allow that full budget
// here for validation, nonce receipt and the compositor round trip together.
const PROOF_WINDOW: Duration = Duration::from_millis(1500);

pub struct Listener {
    socket: UnixListener,
    path: PathBuf,
}

impl Listener {
    pub fn bind(uid: u32) -> io::Result<Self> {
        let path = PathBuf::from(format!(
            "/run/user/{uid}/wros-lock-proof-{}",
            std::process::id()
        ));
        let listener = Self {
            socket: UnixListener::bind(&path)?,
            path,
        };
        listener.socket.set_nonblocking(true)?;
        Ok(listener)
    }

    pub fn fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }

    pub fn accept(&self, wayland: BorrowedFd<'_>) -> io::Result<Option<Challenge>> {
        let (stream, _) = match self.socket.accept() {
            Ok(peer) => peer,
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            Err(err) => return Err(err),
        };
        stream.set_nonblocking(true)?;
        let mut creds = libc::ucred {
            pid: 0,
            uid: u32::MAX,
            gid: u32::MAX,
        };
        let mut len = size_of::<libc::ucred>() as libc::socklen_t;
        let rc = unsafe {
            libc::getsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&raw mut creds).cast(),
                &mut len,
            )
        };
        if rc < 0 || len as usize != size_of::<libc::ucred>() || creds.uid != 0 || creds.pid <= 0 {
            return Ok(None);
        }
        let deadline = Instant::now() + PROOF_WINDOW;
        if send_wayland_fd(&stream, wayland).is_err() {
            return Ok(None);
        }
        Ok(Some(Challenge {
            stream,
            nonce: [0; 32],
            received: 0,
            deadline,
            sync: None,
        }))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn send_wayland_fd(stream: &UnixStream, fd: BorrowedFd<'_>) -> io::Result<()> {
    // Ancillary headers must have cmsghdr alignment.
    let mut control = [0usize; 8];
    let mut tag = b'V';
    let mut iov = libc::iovec {
        iov_base: (&raw mut tag).cast(),
        iov_len: 1,
    };
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &mut iov;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    message.msg_controllen = unsafe { libc::CMSG_SPACE(size_of::<libc::c_int>() as u32) } as usize;
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&message);
        (*header).cmsg_len = libc::CMSG_LEN(size_of::<libc::c_int>() as u32) as usize;
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        libc::CMSG_DATA(header)
            .cast::<libc::c_int>()
            .write(fd.as_raw_fd());
        if libc::sendmsg(stream.as_raw_fd(), &message, libc::MSG_NOSIGNAL) != 1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub struct Challenge {
    stream: UnixStream,
    nonce: [u8; 32],
    received: usize,
    deadline: Instant,
    pub sync: Option<(u64, u64)>,
}

impl Challenge {
    pub fn waiting_fd(&self) -> Option<BorrowedFd<'_>> {
        self.sync.is_none().then(|| self.stream.as_fd())
    }

    pub fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }

    pub fn read_nonce(&mut self) -> io::Result<bool> {
        match self.stream.read(&mut self.nonce[self.received..]) {
            Ok(0) => Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "sleep guard disconnected",
            )),
            Ok(len) => {
                self.received += len;
                Ok(self.received == self.nonce.len())
            }
            Err(err) if err.kind() == io::ErrorKind::WouldBlock => Ok(false),
            Err(err) => Err(err),
        }
    }

    pub fn confirm(mut self) {
        if !self.expired() {
            let _ = self.stream.write_all(&self.nonce);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_challenge_that_expires_while_waiting_to_confirm_sends_no_reply() {
        let (stream, mut guard) = UnixStream::pair().unwrap();
        let nonce = [7; 32];
        guard.write_all(&nonce).unwrap();
        let mut challenge = Challenge {
            stream,
            nonce: [0; 32],
            received: 0,
            deadline: Instant::now() + PROOF_WINDOW,
            sync: None,
        };
        assert!(challenge.read_nonce().unwrap());
        assert!(!challenge.expired());
        // Model the deadline passing after the entry check, during the sleep recheck.
        challenge.deadline = Instant::now();
        assert!(challenge.expired());
        challenge.confirm();
        assert_eq!(guard.read(&mut [0]).unwrap(), 0);
    }
}
