//! Decode one framed request after installing the Linux worker limits.
use std::io::{self, Cursor, Read, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;

use grimoire_core::epub::limits::MAX_IMAGE_BYTES;
use image::{ColorType, ImageDecoder, ImageFormat, ImageReader, Limits};

use super::protocol::{MAX_EDGE, SCRATCH, fit, fits_scratch, invalid, words, write_words};

const ADDRESS_SPACE: usize = 96 * 1024 * 1024;

fn allocation(size: usize) -> io::Result<Vec<u8>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(size).map_err(io::Error::other)?;
    buffer.resize(size, 0);
    Ok(buffer)
}

pub fn worker() -> io::Result<()> {
    // The child owns these endpoints until _exit closes them. Skip the generic
    // File destructor, which can query descriptor flags on debug Rust builds.
    let mut input = ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(0) });
    let mut output = ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(1) });
    let [parent] = words(&mut *input)?;
    confine(parent)?;
    decode_request(&mut *input, &mut *output)
}

fn decode_request(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    let [code, width, height, len] = words(&mut input)?;
    let bounds = (width, height);
    if width == 0 || height == 0 || len as usize > MAX_IMAGE_BYTES {
        return Err(invalid());
    }
    let mut bytes = allocation(len as usize)?;
    input.read_exact(&mut bytes)?;
    let format = image::guess_format(&bytes).map_err(io::Error::other)?;
    if !matches!(
        (code, format),
        (1, ImageFormat::Jpeg)
            | (2, ImageFormat::Png)
            | (3, ImageFormat::Gif)
            | (4, ImageFormat::WebP)
    ) {
        return Err(invalid());
    }
    // Decode from memory. Never ask the codecs for colour profiles or animation frames.
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    limits.max_alloc = Some((SCRATCH - bytes.len()) as u64);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    let source = decoder.dimensions();
    if !fits_scratch(code, source, bytes.len()) {
        return Err(invalid());
    }
    write_words(&mut output, &[source.0, source.1])?;
    let size = fit(source, bounds);
    let raw_len = usize::try_from(decoder.total_bytes()).map_err(io::Error::other)?;
    let remaining = SCRATCH
        .checked_sub(bytes.len())
        .and_then(|left| left.checked_sub(raw_len))
        .ok_or_else(invalid)?;
    limits.max_alloc = Some(remaining as u64);
    decoder.set_limits(limits).map_err(io::Error::other)?;
    let color = decoder.color_type();
    let mut raw = allocation(raw_len)?;
    decoder.read_image(&mut raw).map_err(io::Error::other)?;
    drop(bytes);
    write_words(&mut output, &[size.0, size.1, size.0 * 4])?;
    let mut row = allocation(size.0 as usize * 4)?;
    for y in 0..size.1 {
        let source_y = (2 * y + 1) * source.1 / (2 * size.1);
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let source_x = (2 * x as u32 + 1) * source.0 / (2 * size.0);
            let offset =
                (source_y * source.0 + source_x) as usize * usize::from(color.bytes_per_pixel());
            *pixel = rgba(color, &raw[offset..]).ok_or_else(invalid)?;
        }
        output.write_all(&row)?;
    }
    Ok(())
}

fn rgba(color: ColorType, p: &[u8]) -> Option<[u8; 4]> {
    let high = |i| (u16::from_ne_bytes([p[i], p[i + 1]]) >> 8) as u8;
    Some(match color {
        ColorType::L8 => [p[0], p[0], p[0], 255],
        ColorType::La8 => [p[0], p[0], p[0], p[1]],
        ColorType::Rgb8 => [p[0], p[1], p[2], 255],
        ColorType::Rgba8 => [p[0], p[1], p[2], p[3]],
        ColorType::L16 => [high(0), high(0), high(0), 255],
        ColorType::La16 => [high(0), high(0), high(0), high(2)],
        ColorType::Rgb16 => [high(0), high(2), high(4), 255],
        ColorType::Rgba16 => [high(0), high(2), high(4), high(6)],
        _ => return None,
    })
}

fn confine(parent: u32) -> io::Result<()> {
    const ALLOW: u32 = 0x7fff_0000;
    const KILL: u32 = 0x8000_0000;
    let arch = if cfg!(target_arch = "x86_64") {
        0xc000_003e
    } else if cfg!(target_arch = "aarch64") {
        0xc000_00b7
    } else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "EPUB image worker ABI",
        ));
    };
    let filter = |code, jt, jf, k| libc::sock_filter { code, jt, jf, k };
    let mut filters = vec![
        filter(0x20, 0, 0, 4), // seccomp_data.arch
        filter(0x15, 1, 0, arch),
        filter(0x06, 0, 0, KILL),
        filter(0x20, 0, 0, 0), // seccomp_data.nr
    ];
    for number in [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_close,
        libc::SYS_futex,
        libc::SYS_brk,
        libc::SYS_mmap,
        libc::SYS_mremap,
        libc::SYS_munmap,
        libc::SYS_mprotect,
        libc::SYS_madvise,
        libc::SYS_clock_gettime,
        // WebP's chunk map initializes Rust's randomized hash seed. glibc
        // can mask signals while first setting up its getrandom state.
        libc::SYS_getrandom,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ] {
        filters.push(filter(0x15, 0, 1, number as u32));
        filters.push(filter(0x06, 0, 0, ALLOW));
    }
    filters.push(filter(0x06, 0, 0, KILL));
    let program = libc::sock_fprog {
        len: filters.len() as u16,
        filter: filters.as_mut_ptr(),
    };
    // Fail closed before reading image data. Only stdio and anonymous memory remain
    // accessible, with no filesystem opens, sockets, subprocesses or inherited archive.
    let ok = unsafe {
        libc::getppid() as u32 == parent
            && libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) == 0
            && libc::getppid() as u32 == parent
            && libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) == 0
            && [
                (libc::RLIMIT_AS, ADDRESS_SPACE),
                (libc::RLIMIT_DATA, SCRATCH),
                (libc::RLIMIT_CORE, 0),
            ]
            .into_iter()
            .all(|(resource, size)| {
                libc::setrlimit(
                    resource,
                    &libc::rlimit {
                        rlim_cur: size as libc::rlim_t,
                        rlim_max: size as libc::rlim_t,
                    },
                ) == 0
            })
            && libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
            && libc::prctl(
                libc::PR_SET_SECCOMP,
                libc::SECCOMP_MODE_FILTER,
                &program,
                0,
                0,
            ) == 0
    };
    if ok {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
