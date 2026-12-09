//! Start, supervise and reap the private EPUB bitmap decoder.

use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use grimoire_core::epub::limits::MAX_IMAGE_BYTES;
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
    let Ok(worker) = std::env::current_exe().map(|exe| exe.with_file_name("wros-epub-picture"))
    else {
        return Decoded::default();
    };
    decode_with_worker(
        &worker,
        &[],
        JOB_TIME,
        bytes,
        media_type,
        bounds,
        cancelled,
        on_probe,
    )
}

#[allow(clippy::too_many_arguments)]
fn decode_with_worker(
    worker: &Path,
    args: &[&str],
    job_time: Duration,
    bytes: Vec<u8>,
    media_type: &str,
    bounds: Size,
    cancelled: impl Fn() -> bool,
    on_probe: impl FnOnce(Size),
) -> Decoded {
    let mut result = Decoded::default();
    if bounds.0 == 0 || bounds.1 == 0 || bytes.len() > MAX_IMAGE_BYTES {
        return result;
    }
    let deadline = Instant::now() + job_time;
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
        let mut child = Command::new(worker)
            .args(args)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn find_bin(name: &str) -> Option<PathBuf> {
        for dir in ["/usr/bin", "/bin"] {
            let path = PathBuf::from(dir).join(name);
            if path.is_file() {
                return Some(path);
            }
        }
        std::env::var_os("PATH").and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join(name))
                .find(|p| p.is_file())
        })
    }

    #[test]
    fn protocol_source_pixel_and_output_fit_limits_hold() {
        assert_eq!(source_pixels((0, 10)), None);
        assert_eq!(source_pixels((10, 0)), None);
        assert_eq!(source_pixels((8192, 976)), Some(7_995_392));
        assert_eq!(source_pixels((8193, 1)), None);
        assert_eq!(source_pixels((1, 8193)), None);
        assert_eq!(source_pixels((4000, 2000)), Some(8_000_000));
        assert_eq!(source_pixels((4001, 2000)), None);
        assert_eq!(source_pixels((u32::MAX, 2)), None);

        // Largest proportional fit without enlargement, capped at 2M output pixels.
        assert_eq!(fit((4000, 2000), (4000, 2000)), (2000, 1000));
        assert_eq!(fit((2828, 2828), (2828, 2828)), (1414, 1414));
        assert_eq!(fit((64, 32), (800, 600)), (64, 32));
        assert_eq!(fit((8192, 976), (800, 600)), (800, 95));
        assert_eq!(fit((1, 8192), (800, 600)), (1, 600));
    }

    #[test]
    fn oversized_input_and_zero_bounds_are_refused_before_spawn() {
        let missing = Path::new("/nonexistent/wros-epub-picture");
        let over = decode_with_worker(
            missing,
            &[],
            JOB_TIME,
            vec![0; MAX_IMAGE_BYTES + 1],
            "image/png",
            (100, 100),
            || false,
            |_| panic!("should not probe oversized input"),
        );
        assert!(over.source.is_none() && over.bitmap.is_none() && !over.cache_full);

        let zero = decode_with_worker(
            missing,
            &[],
            JOB_TIME,
            vec![0; 16],
            "image/png",
            (0, 100),
            || false,
            |_| panic!("should not probe zero-bound request"),
        );
        assert!(zero.source.is_none() && zero.bitmap.is_none() && !zero.cache_full);
    }

    #[test]
    fn timed_out_and_cancelled_jobs_are_killed_and_next_job_still_works() {
        let Some(sh) = find_bin("sh") else {
            return;
        };
        // 1. Timed-out child (sleeps 5s) must be killed and reaped promptly.
        let started = Instant::now();
        let timed_out = decode_with_worker(
            &sh,
            &["-c", "sleep 5"],
            Duration::from_millis(60),
            vec![1, 2, 3, 4],
            "image/png",
            (4, 4),
            || false,
            |_| panic!("hung worker should not probe"),
        );
        assert!(timed_out.bitmap.is_none());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "timed-out worker was not killed promptly: {:?}",
            started.elapsed()
        );

        // 2. Cancelled child must also be killed and release DECODER.
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let cancelled = decode_with_worker(
            &sh,
            &["-c", "sleep 5"],
            Duration::from_secs(5),
            vec![1, 2, 3, 4],
            "image/png",
            (4, 4),
            || {
                if started.elapsed() >= Duration::from_millis(40) {
                    cancel.store(true, Ordering::Relaxed);
                }
                cancel.load(Ordering::Relaxed)
            },
            |_| panic!("cancelled worker should not probe"),
        );
        assert!(cancelled.bitmap.is_none());
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "cancelled worker was not killed promptly: {:?}",
            started.elapsed()
        );

        // 3. The very next job after kill/reap still acquires DECODER and decodes a valid 1x1 bitmap.
        // Emit wire response for 1x1 RGBA [0x11, 0x22, 0x33, 0xff]:
        // [w=1, h=1, x=1, y=1, stride=4] + 4 pixel bytes.
        let mut probed = None;
        let next = decode_with_worker(
            &sh,
            &[
                "-c",
                "cat >/dev/null; printf '\\001\\000\\000\\000\\001\\000\\000\\000\\001\\000\\000\\000\\001\\000\\000\\000\\004\\000\\000\\000\\021\\042\\063\\377'",
            ],
            JOB_TIME,
            vec![1, 2, 3, 4],
            "image/png",
            (10, 10),
            || false,
            |size| probed = Some(size),
        );
        assert_eq!(probed, Some((1, 1)));
        assert_eq!(next.source, Some((1, 1)));
        let mut bmp = next
            .bitmap
            .expect("next job should succeed after killed job");
        assert_eq!(bmp.size(), (1, 1));
        assert_eq!(bmp.pixels_mut(), &[0x11, 0x22, 0x33, 0xff]);
    }
}
