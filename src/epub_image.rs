//! Start, supervise and reap the private EPUB bitmap decoder.

use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use grimoire_core::epub::limits::MAX_IMAGE_BYTES;
use wros_wayland::image::Bitmap;

mod protocol;
use crate::worker_pipe::Pipe;
pub use protocol::{MAX_OUTPUT_PIXELS, Size, fit};
use protocol::{fits_scratch, invalid, source_pixels_for_format, words, write_words};

pub const JOB_TIME: Duration = Duration::from_millis(500);
static DECODER: Mutex<()> = Mutex::new(());

#[derive(Default)]
pub struct Decoded {
    pub source: Option<Size>,
    pub bitmap: Option<Bitmap>,
    pub cache_full: bool,
    pub transient: bool,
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

/// Zero-allocation header dimension probe for double-buffered codecs (GIF and
/// WebP) so pictures above `MAX_DOUBLE_BUFFERED_PIXELS` are refused before
/// spawning the worker process.
fn header_size(code: u32, bytes: &[u8]) -> Option<Size> {
    match code {
        3 => {
            let hdr = bytes.get(..10)?;
            if &hdr[..6] != b"GIF87a" && &hdr[..6] != b"GIF89a" {
                return None;
            }
            let w = u32::from(u16::from_le_bytes([hdr[6], hdr[7]]));
            let h = u32::from(u16::from_le_bytes([hdr[8], hdr[9]]));
            Some((w, h))
        }
        4 => {
            if bytes.get(..4) != Some(b"RIFF".as_slice())
                || bytes.get(8..12) != Some(b"WEBP".as_slice())
            {
                return None;
            }
            match bytes.get(12..16)? {
                b"VP8X" => {
                    let b = bytes.get(24..30)?;
                    let w =
                        1 + (u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16));
                    let h =
                        1 + (u32::from(b[3]) | (u32::from(b[4]) << 8) | (u32::from(b[5]) << 16));
                    Some((w, h))
                }
                b"VP8L" => {
                    let b = bytes.get(20..25)?;
                    if b[0] != 0x2f {
                        return None;
                    }
                    let bits = u32::from_le_bytes([b[1], b[2], b[3], b[4]]);
                    let w = (bits & 0x3fff) + 1;
                    let h = ((bits >> 14) & 0x3fff) + 1;
                    Some((w, h))
                }
                b"VP8 " => {
                    let b = bytes.get(20..30)?;
                    if (b[0] & 1) != 0 || b[3..6] != [0x9d, 0x01, 0x2a] {
                        return None;
                    }
                    let w = u32::from(u16::from_le_bytes([b[6], b[7]]) & 0x3fff);
                    let h = u32::from(u16::from_le_bytes([b[8], b[9]]) & 0x3fff);
                    Some((w, h))
                }
                _ => None,
            }
        }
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
    let Some(code) = format_code(media_type) else {
        return result;
    };
    if let Some(size) = header_size(code, &bytes)
        && !fits_scratch(code, size, bytes.len())
    {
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
            source_pixels_for_format(code, (w, h)).ok_or_else(invalid)?;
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
    if let Err(err) = run() {
        result.bitmap = None;
        if matches!(
            err.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
        ) {
            result.transient = true;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// For a stand-in that answers at once: a busy machine may need longer than [`JOB_TIME`]
    /// to start a shell.
    const PLENTY: Duration = Duration::from_secs(60);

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

    fn gif_header(w: u16, h: u16) -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out
    }

    fn webp_vp8l_header(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(25);
        out.extend_from_slice(b"RIFF\x11\x00\x00\x00WEBPVP8L\x05\x00\x00\x00\x2f");
        let bits = (w - 1) | ((h - 1) << 14);
        out.extend_from_slice(&bits.to_le_bytes());
        out
    }

    fn webp_vp8x_header(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::with_capacity(30);
        out.extend_from_slice(b"RIFF\x16\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x00\x00\x00\x00");
        let wm1 = (w - 1).to_le_bytes();
        let hm1 = (h - 1).to_le_bytes();
        out.extend_from_slice(&wm1[..3]);
        out.extend_from_slice(&hm1[..3]);
        out
    }

    fn webp_vp8_header(w: u16, h: u16) -> Vec<u8> {
        let mut out = Vec::with_capacity(30);
        out.extend_from_slice(b"RIFF\x16\x00\x00\x00WEBPVP8 \x0a\x00\x00\x00");
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x9d, 0x01, 0x2a]);
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out
    }

    #[test]
    fn protocol_source_pixel_and_output_fit_limits_hold() {
        for code in [1, 2] {
            assert_eq!(source_pixels_for_format(code, (0, 10)), None);
            assert_eq!(source_pixels_for_format(code, (10, 0)), None);
            assert_eq!(source_pixels_for_format(code, (8192, 976)), Some(7_995_392));
            assert_eq!(source_pixels_for_format(code, (8193, 1)), None);
            assert_eq!(source_pixels_for_format(code, (1, 8193)), None);
            assert_eq!(
                source_pixels_for_format(code, (4000, 2000)),
                Some(8_000_000)
            );
            assert_eq!(source_pixels_for_format(code, (4001, 2000)), None);
            assert_eq!(source_pixels_for_format(code, (u32::MAX, 2)), None);
        }
        // Double-buffered codecs (GIF=3, WebP=4) are capped at 3.5M source pixels
        // and must also fit 8 * source_pixels + input_len + DOUBLE_BUFFERED_OVERHEAD <= SCRATCH.
        let max_input_at_cap =
            protocol::SCRATCH - 8 * 3_500_000 - protocol::DOUBLE_BUFFERED_OVERHEAD;
        for code in [3, 4] {
            assert_eq!(source_pixels_for_format(code, (8192, 427)), Some(3_497_984));
            assert_eq!(
                source_pixels_for_format(code, (3500, 1000)),
                Some(3_500_000)
            );
            assert_eq!(source_pixels_for_format(code, (8192, 428)), None);
            assert_eq!(source_pixels_for_format(code, (8192, 976)), None);
            assert_eq!(source_pixels_for_format(code, (8193, 1)), None);
            assert!(fits_scratch(code, (3500, 1000), max_input_at_cap));
            assert!(!fits_scratch(code, (3500, 1000), max_input_at_cap + 1));
            assert!(!fits_scratch(code, (3500, 1000), MAX_IMAGE_BYTES));
        }

        // Largest proportional fit without enlargement, capped at 2M output pixels.
        assert_eq!(fit((4000, 2000), (4000, 2000)), (2000, 1000));
        assert_eq!(fit((2828, 2828), (2828, 2828)), (1414, 1414));
        assert_eq!(fit((64, 32), (800, 600)), (64, 32));
        assert_eq!(fit((8192, 976), (800, 600)), (800, 95));
        assert_eq!(fit((1, 8192), (800, 600)), (1, 600));
    }

    #[test]
    fn oversized_input_zero_bounds_and_over_cap_gif_webp_are_refused_before_spawn() {
        // Verify header_size accurately extracts dimensions for all four header shapes.
        assert_eq!(header_size(3, &gif_header(8192, 427)), Some((8192, 427)));
        assert_eq!(
            header_size(4, &webp_vp8l_header(8192, 427)),
            Some((8192, 427))
        );
        assert_eq!(
            header_size(4, &webp_vp8x_header(8192, 976)),
            Some((8192, 976))
        );
        assert_eq!(
            header_size(4, &webp_vp8_header(8192, 976)),
            Some((8192, 976))
        );

        let Some(sh) = find_bin("sh") else {
            return;
        };
        // Use a real POSIX sh fixture that creates a marker file using shell redirection
        // (no PATH required under env_clear) whenever a worker process actually spawns.
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("spawned");
        let marker_arg = marker.to_str().unwrap();
        let args = ["-c", r#": > "$1""#, "_", marker_arg];

        let refused: Vec<(&str, Vec<u8>, Size)> = vec![
            ("image/png", vec![0; MAX_IMAGE_BYTES + 1], (100, 100)),
            ("image/png", vec![0; 16], (0, 100)),
            ("image/png", vec![0; 16], (100, 0)),
            ("image/gif", gif_header(8192, 428), (800, 600)),
            ("image/gif", gif_header(8192, 976), (800, 600)),
            (
                "image/gif",
                {
                    // 3500x1000 (at the 3.5M cap) with a 4 MiB incompressible payload:
                    // 8 * 3.5M + 4 MiB + overhead exceeds 32 MiB SCRATCH, refused before spawn.
                    let mut large = gif_header(3500, 1000);
                    large.resize(4 * 1024 * 1024, 0x5a);
                    large
                },
                (800, 600),
            ),
            (
                "image/webp",
                {
                    let mut large = webp_vp8l_header(3500, 1000);
                    large.resize(4 * 1024 * 1024, 0x5a);
                    large
                },
                (800, 600),
            ),
            ("image/webp", webp_vp8l_header(8192, 428), (800, 600)),
            ("image/webp", webp_vp8l_header(8192, 976), (800, 600)),
            ("image/webp", webp_vp8x_header(8192, 976), (800, 600)),
            ("image/webp", webp_vp8_header(8192, 976), (800, 600)),
        ];
        for (media_type, payload, bounds) in refused {
            let decoded = decode_with_worker(
                &sh,
                &args,
                PLENTY,
                payload,
                media_type,
                bounds,
                || false,
                |_| panic!("refused {media_type} {bounds:?} should not probe"),
            );
            assert!(decoded.source.is_none() && decoded.bitmap.is_none() && !decoded.cache_full);
            assert!(
                !marker.exists(),
                "worker spawned for refused {media_type} {bounds:?}"
            );
        }

        // Prove the marker fixture itself works when a valid request passes the pre-spawn guards.
        let _ = decode_with_worker(
            &sh,
            &args,
            PLENTY,
            gif_header(16, 16),
            "image/gif",
            (100, 100),
            || false,
            |_| {},
        );
        assert!(
            marker.exists(),
            "marker fixture did not record spawn for valid request"
        );
    }

    #[test]
    fn timed_out_and_cancelled_jobs_are_killed_and_next_job_still_works() {
        let (Some(sh), Some(sleep), Some(cat)) =
            (find_bin("sh"), find_bin("sleep"), find_bin("cat"))
        else {
            return;
        };
        // The worker runs with an empty environment, so the shell has no PATH.
        // In a build sandbox its fallback path has no `sleep` or `cat`: the
        // shell would exit at once and the request write could hit a closed pipe.
        let temp = tempfile::tempdir().unwrap();
        let timeout_marker = temp.path().join("timeout-live");
        let cancel_marker = temp.path().join("cancel-live");
        let sleep_with_marker = |marker: &Path| {
            format!(
                "printf live > '{}'; exec {} 300",
                marker.display(),
                sleep.display()
            )
        };
        let sleep_timeout = sleep_with_marker(&timeout_marker);
        let sleep_cancel = sleep_with_marker(&cancel_marker);
        let reply = format!(
            "{} >/dev/null; printf '\\001\\000\\000\\000\\001\\000\\000\\000\\001\\000\\000\\000\\001\\000\\000\\000\\004\\000\\000\\000\\021\\042\\063\\377'",
            cat.display()
        );
        // 1. Timed-out child must start, be killed, and be reaped long before its sleep ends.
        let started = Instant::now();
        let timed_out = decode_with_worker(
            &sh,
            &["-c", &sleep_timeout],
            Duration::from_secs(2),
            vec![1, 2, 3, 4],
            "image/png",
            (4, 4),
            || false,
            |_| panic!("hung worker should not probe"),
        );
        assert!(timed_out.bitmap.is_none());
        assert!(timed_out.transient);
        assert!(
            timeout_marker.exists(),
            "timed-out child did not reach live sleep before timeout"
        );
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "timed-out worker was not killed promptly: {:?}",
            started.elapsed()
        );

        // 2. Cancelled child must reach live sleep before cancel, then be killed and release DECODER.
        let cancel = AtomicBool::new(false);
        let started = Instant::now();
        let cancelled = decode_with_worker(
            &sh,
            &["-c", &sleep_cancel],
            Duration::from_secs(300),
            vec![1, 2, 3, 4],
            "image/png",
            (4, 4),
            || {
                if cancel_marker.exists() {
                    cancel.store(true, Ordering::Relaxed);
                }
                cancel.load(Ordering::Relaxed)
            },
            |_| panic!("cancelled worker should not probe"),
        );
        assert!(cancelled.bitmap.is_none());
        assert!(cancelled.transient);
        assert!(
            cancel_marker.exists(),
            "cancelled child did not reach live sleep before cancel"
        );
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "cancelled worker was not killed promptly: {:?}",
            started.elapsed()
        );

        // 3. The very next job after kill/reap still acquires DECODER and decodes a valid 1x1 bitmap.
        // Emit wire response for 1x1 RGBA [0x11, 0x22, 0x33, 0xff]:
        // [w=1, h=1, x=1, y=1, stride=4] + 4 pixel bytes.
        let mut probed = None;
        let next = decode_with_worker(
            &sh,
            &["-c", &reply],
            PLENTY,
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

    #[test]
    fn rc36_cr214_053_timeout_and_cancel_mark_decoded_as_transient() {
        let (Some(sh), Some(sleep)) = (find_bin("sh"), find_bin("sleep")) else {
            return;
        };
        let sleep_five = format!("{} 5", sleep.display());
        let timed_out = decode_with_worker(
            &sh,
            &["-c", &sleep_five],
            Duration::from_millis(40),
            vec![1, 2, 3, 4],
            "image/png",
            (4, 4),
            || false,
            |_| {},
        );
        assert!(timed_out.bitmap.is_none());
        assert!(timed_out.transient, "timeout must be marked transient");

        let cancelled = decode_with_worker(
            &sh,
            &["-c", &sleep_five],
            Duration::from_secs(5),
            vec![1, 2, 3, 4],
            "image/png",
            (4, 4),
            || true,
            |_| {},
        );
        assert!(cancelled.bitmap.is_none());
        assert!(cancelled.transient, "cancellation must be marked transient");

        // A permanent rejection (unsupported media type) is NOT transient.
        let unsupported = decode_with_worker(
            &sh,
            &["-c", "exit 1"],
            PLENTY,
            vec![1, 2, 3, 4],
            "image/bmp",
            (4, 4),
            || false,
            |_| {},
        );
        assert!(!unsupported.transient);
    }
}
