//! Start, supervise and reap the private EPUB bitmap decoder.

use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use wros_wayland::image::Bitmap;

mod protocol;
pub use protocol::{MAX_OUTPUT_PIXELS, Size, fit};
use protocol::{invalid, source_pixels, words, write_words};

pub const JOB_TIME: Duration = Duration::from_millis(500);
static DECODER: Mutex<()> = Mutex::new(());

#[derive(Default)]
pub struct Decoded {
    pub source: Option<Size>,
    pub bitmap: Option<Bitmap>,
    pub cache_full: bool,
}

fn format_code(media_type: &str) -> Option<u32> {
    match media_type {
        "image/jpeg" => Some(1),
        "image/png" => Some(2),
        "image/gif" => Some(3),
        "image/webp" => Some(4),
        _ => None,
    }
}

/// Decode at most one visible image. The caller owns the bounded ZIP bytes.
pub fn decode(
    bytes: Vec<u8>,
    media_type: &str,
    bounds: Size,
    cancelled: impl Fn() -> bool,
    on_probe: impl FnOnce(Size),
) -> Decoded {
    let mut result = Decoded::default();
    let deadline = Instant::now() + JOB_TIME;
    let check = || {
        if cancelled() || Instant::now() >= deadline {
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "EPUB picture retired",
            ))
        } else {
            Ok(())
        }
    };
    let run = || -> io::Result<()> {
        let _serial = loop {
            check()?;
            match DECODER.try_lock() {
                Ok(guard) => break guard,
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                Err(std::sync::TryLockError::Poisoned(_)) => return Err(invalid()),
            }
        };
        let code = format_code(media_type).ok_or_else(invalid)?;
        let mut child = Command::new(std::env::current_exe()?.with_file_name("wros-epub-picture"))
            .env_clear()
            .current_dir("/")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let transfer = (|| {
            let mut request = Pipe::new(child.stdin.take().ok_or_else(invalid)?, &check)?;
            write_words(
                &mut request,
                &[
                    std::process::id(),
                    code,
                    bounds.0,
                    bounds.1,
                    bytes.len() as u32,
                ],
            )?;
            request.write_all(&bytes)?;
            drop(request);
            drop(bytes);
            let mut response = Pipe::new(child.stdout.take().ok_or_else(invalid)?, &check)?;
            let [w, h] = words(&mut response)?;
            source_pixels((w, h)).ok_or_else(invalid)?;
            result.source = Some((w, h));
            on_probe((w, h));
            let [x, y, stride] = words(&mut response)?;
            if (x, y) != fit((w, h), bounds) || stride != x * 4 {
                return Err(invalid());
            }
            let Some(mut bitmap) = Bitmap::allocate(x, y) else {
                result.cache_full = true;
                return Err(invalid());
            };
            response.read_exact(bitmap.pixels_mut())?;
            if response.read(&mut [0])? != 0 {
                return Err(invalid());
            }
            check()?;
            result.bitmap = Some(bitmap);
            Ok(())
        })();
        let result = transfer.and_then(|()| {
            loop {
                check()?;
                if let Some(status) = child.try_wait()? {
                    break if status.success() {
                        Ok(())
                    } else {
                        Err(invalid())
                    };
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        if result.is_err() {
            let _ = child.kill();
            child.wait()?;
        }
        result
    };
    if run().is_err() {
        result.bitmap = None;
    }
    result
}

struct Pipe<'a, T> {
    stream: T,
    check: &'a dyn Fn() -> io::Result<()>,
}

impl<'a, T: AsRawFd> Pipe<'a, T> {
    fn new(stream: T, check: &'a dyn Fn() -> io::Result<()>) -> io::Result<Self> {
        let fd = stream.as_raw_fd();
        // This wrapper has exclusive ownership of the pipe endpoint.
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

impl<T: Read + AsRawFd> Read for Pipe<'_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.transfer(|pipe| pipe.read(buf))
    }
}

impl<T: Write + AsRawFd> Write for Pipe<'_, T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.transfer(|pipe| pipe.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        (self.check)()
    }
}
