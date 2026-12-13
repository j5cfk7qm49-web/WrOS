//! Deadline-aware process I/O shared by the EPUB and PDF workers.

use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::time::Duration;

pub struct Pipe<'a, T> {
    stream: T,
    check: &'a dyn Fn() -> io::Result<()>,
}

impl<'a, T: AsFd> Pipe<'a, T> {
    pub fn new(stream: T, check: &'a dyn Fn() -> io::Result<()>) -> io::Result<Self> {
        let fd = stream.as_fd().as_raw_fd();
        // The worker supervisor owns the endpoint and keeps it nonblocking.
        if unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { stream, check })
    }

    fn transfer(
        &mut self,
        mut action: impl FnMut(&mut T) -> io::Result<usize>,
    ) -> io::Result<usize> {
        loop {
            (self.check)()?;
            match action(&mut self.stream) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                result => return result,
            }
        }
    }
}

impl<T: Read + AsFd> Read for Pipe<'_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.transfer(|pipe| pipe.read(buf))
    }
}

impl<T: Write + AsFd> Write for Pipe<'_, T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.transfer(|pipe| pipe.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        (self.check)()
    }
}
