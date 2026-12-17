#![cfg(target_os = "linux")]

use std::io::{Cursor, Read, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use grimoire_core::epub::limits::MAX_IMAGE_BYTES;
use image::codecs::{gif::GifEncoder, jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder};
use image::{Delay, ExtendedColorType, Frame, ImageEncoder, RgbaImage};

fn read_vmhwm_kib(pid: u32) -> Option<u64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

struct WorkerRun {
    status: ExitStatus,
    response: Vec<u8>,
    elapsed: Duration,
    vmhwm_kib: Option<u64>,
}

fn run_worker_measured(format: u32, bytes: &[u8], bound: (u32, u32)) -> WorkerRun {
    let started = Instant::now();
    let mut child = Command::new(env!("CARGO_BIN_EXE_wros-epub-picture"))
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_mon = Arc::clone(&stop);
    let monitor = thread::spawn(move || {
        let mut peak: Option<u64> = None;
        while !stop_mon.load(Ordering::Relaxed) {
            if let Some(kib) = read_vmhwm_kib(pid) {
                peak = Some(peak.map_or(kib, |prev| prev.max(kib)));
            }
            thread::sleep(Duration::from_micros(500));
        }
        peak
    });

    let mut request = child.stdin.take().unwrap();
    let mut write_ok = true;
    for word in [
        std::process::id(),
        format,
        bound.0,
        bound.1,
        bytes.len() as u32,
    ] {
        if request.write_all(&word.to_le_bytes()).is_err() {
            write_ok = false;
            break;
        }
    }
    if write_ok {
        let _ = request.write_all(bytes);
    }
    drop(request);

    let mut response = Vec::new();
    let _ = child.stdout.take().unwrap().read_to_end(&mut response);
    let status = child.wait().unwrap();
    stop.store(true, Ordering::Relaxed);
    let vmhwm_kib = monitor.join().ok().flatten();
    WorkerRun {
        status,
        response,
        elapsed: started.elapsed(),
        vmhwm_kib,
    }
}

fn worker(format: u32, bytes: &[u8], bound: (u32, u32)) -> (bool, Vec<u8>) {
    let run = run_worker_measured(format, bytes, bound);
    (run.status.success(), run.response)
}

fn header(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect()
}

fn encode_png_rgb8(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let pixels = rgb.repeat((w as usize) * (h as usize));
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&pixels, w, h, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

/// Builds a 1x1 PNG whose IHDR dimensions are patched to 8192x8192 (67M px)
/// with a freshly recomputed big-endian CRC32 over bytes 12..29 so decoders
/// reject it on the pixel limit rather than a checksum mismatch.
fn png_bomb_8192x8192() -> Vec<u8> {
    let mut bomb = encode_png_rgba8(1, 1, [0, 0, 0, 255]);
    bomb[16..20].copy_from_slice(&8192u32.to_be_bytes());
    bomb[20..24].copy_from_slice(&8192u32.to_be_bytes());
    let crc = crc32(&bomb[12..29]);
    bomb[29..33].copy_from_slice(&crc.to_be_bytes());
    bomb
}

fn encode_png_rgba8(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let pixels = rgba.repeat((w as usize) * (h as usize));
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&pixels, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

fn encode_png_l16(w: u32, h: u32, value: u16) -> Vec<u8> {
    // `image::PngEncoder` expects native-endian 16-bit sample bytes.
    let pixels = value.to_ne_bytes().repeat((w as usize) * (h as usize));
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&pixels, w, h, ExtendedColorType::L16)
        .unwrap();
    out
}

fn encode_png_rgba16(w: u32, h: u32, rgba: [u16; 4]) -> Vec<u8> {
    let mut one = [0u8; 8];
    for (i, ch) in rgba.into_iter().enumerate() {
        one[i * 2..i * 2 + 2].copy_from_slice(&ch.to_ne_bytes());
    }
    let pixels = one.repeat((w as usize) * (h as usize));
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(&pixels, w, h, ExtendedColorType::Rgba16)
        .unwrap();
    out
}

fn encode_jpeg_rgb8(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let pixels = rgb.repeat((w as usize) * (h as usize));
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 80)
        .encode(&pixels, w, h, ExtendedColorType::Rgb8)
        .unwrap();
    out
}

fn encode_gif_rgba8(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let pixels = rgba.repeat((w as usize) * (h as usize));
    let mut out = Vec::new();
    GifEncoder::new(&mut out)
        .encode(&pixels, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

/// Builds a GIF whose logical screen is `w x h` while frame 0 is cropped to
/// `(left=1, top=0, width=w-1, height=h)`, forcing `image`'s GIF decoder down
/// its worst-case double-buffered RGBA path.
fn encode_gif_cropped_rgba8(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let fw = w - 1;
    let pixels = rgba.repeat((fw as usize) * (h as usize));
    let frame = Frame::from_parts(
        RgbaImage::from_raw(fw, h, pixels).unwrap(),
        1,
        0,
        Delay::from_numer_denom_ms(0, 1),
    );
    let mut out = Vec::new();
    GifEncoder::new(&mut out).encode_frame(frame).unwrap();
    out[6..8].copy_from_slice(&(w as u16).to_le_bytes());
    out
}

fn encode_webp_rgba8(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let pixels = rgba.repeat((w as usize) * (h as usize));
    let mut out = Vec::new();
    WebPEncoder::new_lossless(&mut out)
        .write_image(&pixels, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    out
}

// Valid 8x8 Adobe APP14 CMYK JPEG filled with CMYK (0, 255, 255, 0) = pure red.
const CMYK_JPEG_RED_8X8: &[u8] = &[
    0xff, 0xd8, 0xff, 0xee, 0x00, 0x0e, 0x41, 0x64, 0x6f, 0x62, 0x65, 0x00, 0x64, 0x00, 0x00, 0x00,
    0x00, 0x00, 0xff, 0xdb, 0x00, 0x43, 0x00, 0x02, 0x01, 0x01, 0x01, 0x01, 0x01, 0x02, 0x01, 0x01,
    0x01, 0x02, 0x02, 0x02, 0x02, 0x02, 0x04, 0x03, 0x02, 0x02, 0x02, 0x02, 0x05, 0x04, 0x04, 0x03,
    0x04, 0x06, 0x05, 0x06, 0x06, 0x06, 0x05, 0x06, 0x06, 0x06, 0x07, 0x09, 0x08, 0x06, 0x07, 0x09,
    0x07, 0x06, 0x06, 0x08, 0x0b, 0x08, 0x09, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x06, 0x08, 0x0b, 0x0c,
    0x0b, 0x0a, 0x0c, 0x09, 0x0a, 0x0a, 0x0a, 0xff, 0xc0, 0x00, 0x14, 0x08, 0x00, 0x08, 0x00, 0x08,
    0x04, 0x43, 0x11, 0x00, 0x4d, 0x11, 0x00, 0x59, 0x11, 0x00, 0x4b, 0x11, 0x00, 0xff, 0xc4, 0x00,
    0x1f, 0x00, 0x00, 0x01, 0x05, 0x01, 0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0xff, 0xc4,
    0x00, 0xb5, 0x10, 0x00, 0x02, 0x01, 0x03, 0x03, 0x02, 0x04, 0x03, 0x05, 0x05, 0x04, 0x04, 0x00,
    0x00, 0x01, 0x7d, 0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13,
    0x51, 0x61, 0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15,
    0x52, 0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25,
    0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46,
    0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66,
    0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86,
    0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4,
    0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2,
    0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9,
    0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5,
    0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xff, 0xda, 0x00, 0x0e, 0x04, 0x43, 0x00, 0x4d, 0x00, 0x59, 0x00,
    0x4b, 0x00, 0x00, 0x3f, 0x00, 0xfd, 0xfc, 0xaf, 0xe7, 0xfe, 0xbf, 0x9f, 0xfa, 0xfd, 0xfc, 0xaf,
    0xff, 0xd9,
];

#[test]
fn confined_picture_worker_returns_display_sized_pixels_for_all_four_codecs() {
    let color = [192, 64, 32, 255];
    let rgba = color.repeat(24);
    let rgb = color[..3].repeat(24);
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 100)
        .encode(&rgb, 6, 4, ExtendedColorType::Rgb8)
        .unwrap();
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(
            &[192, 64, 32, 128].repeat(24),
            6,
            4,
            ExtendedColorType::Rgba8,
        )
        .unwrap();
    let mut gif = Vec::new();
    GifEncoder::new(&mut gif)
        .encode_frames([
            Frame::new(RgbaImage::from_raw(6, 4, rgba.clone()).unwrap()),
            Frame::new(RgbaImage::from_raw(6, 4, [0, 255, 0, 255].repeat(24)).unwrap()),
        ])
        .unwrap();
    let mut webp = Vec::new();
    WebPEncoder::new_lossless(&mut webp)
        .write_image(&rgba, 6, 4, ExtendedColorType::Rgba8)
        .unwrap();
    for (code, fixture) in [(1, jpeg), (2, png), (3, gif), (4, webp)] {
        let (success, result) = worker(code, &fixture, (3, 5));
        assert!(
            success,
            "decoder {code} stopped after {} bytes",
            result.len()
        );
        assert_eq!(header(&result[..20]), [6, 4, 3, 2, 12]);
        assert_eq!(result.len(), 20 + 24);
        for p in result[20..].as_chunks::<4>().0 {
            let expected = if code == 2 { [192, 64, 32, 128] } else { color };
            for (actual, expected) in p.iter().zip(expected) {
                assert!(
                    actual.abs_diff(expected) <= u8::from(code == 1),
                    "codec {code}: {p:?}"
                );
            }
        }
    }
}

#[test]
fn confined_worker_refuses_unsupported_and_oversized_pictures() {
    assert_eq!(
        worker(2, b"<svg xmlns='http://www.w3.org/2000/svg'/>", (100, 100)),
        (false, vec![])
    );
    assert_eq!(worker(1, &[0xff, 0xd8, 0xff], (100, 100)), (false, vec![]));

    // A tiny GIF stream advertising a logical screen beyond the permitted edge.
    let mut gif = Vec::new();
    GifEncoder::new(&mut gif)
        .encode(&[0, 0, 0, 255], 1, 1, ExtendedColorType::Rgba8)
        .unwrap();
    gif[6..8].copy_from_slice(&8193u16.to_le_bytes());
    assert_eq!(worker(3, &gif, (100, 100)), (false, vec![]));
    gif[6..8].copy_from_slice(&8192u16.to_le_bytes());
    gif[8..10].copy_from_slice(&1000u16.to_le_bytes());
    assert_eq!(worker(3, &gif, (100, 100)), (false, vec![]));
}

#[test]
fn worst_case_8192_edge_pictures_for_all_four_codecs() {
    let png_rgb = encode_png_rgb8(8192, 976, [64, 128, 192]);
    let run = run_worker_measured(2, &png_rgb, (800, 600));
    assert!(run.status.success(), "PNG RGB8 8192x976 failed");
    assert_eq!(header(&run.response[..20]), [8192, 976, 800, 95, 3200]);
    assert_eq!(run.response.len(), 20 + 800 * 95 * 4);

    let png_rgba = encode_png_rgba8(8192, 976, [64, 128, 192, 255]);
    let run = run_worker_measured(2, &png_rgba, (800, 600));
    assert!(run.status.success(), "PNG RGBA8 8192x976 failed");
    assert_eq!(header(&run.response[..20]), [8192, 976, 800, 95, 3200]);

    let png_tall = encode_png_rgb8(1, 8192, [32, 64, 96]);
    let run = run_worker_measured(2, &png_tall, (800, 600));
    assert!(run.status.success(), "PNG RGB8 1x8192 failed");
    assert_eq!(header(&run.response[..20]), [1, 8192, 1, 600, 4]);

    let jpeg = encode_jpeg_rgb8(8192, 976, [64, 128, 192]);
    let run = run_worker_measured(1, &jpeg, (800, 600));
    assert!(run.status.success(), "JPEG RGB8 8192x976 failed");
    assert_eq!(header(&run.response[..20]), [8192, 976, 800, 95, 3200]);

    // Double-buffered codecs (GIF and WebP) are capped at 3.5M source pixels so
    // even worst-case cropped GIF and transform-encoded WebP fit inside 32 MiB.
    let gif_fit = encode_gif_rgba8(8192, 427, [64, 128, 192, 255]);
    let run = run_worker_measured(3, &gif_fit, (800, 600));
    assert!(run.status.success(), "GIF 8192x427 failed");
    assert_eq!(header(&run.response[..20]), [8192, 427, 800, 41, 3200]);

    let gif_cropped = encode_gif_cropped_rgba8(8192, 427, [64, 128, 192, 255]);
    let run = run_worker_measured(3, &gif_cropped, (800, 600));
    assert!(run.status.success(), "GIF cropped 8192x427 failed");
    assert_eq!(header(&run.response[..20]), [8192, 427, 800, 41, 3200]);

    // Over 3.5M source pixels: worker refuses cleanly (exit 1, not killed by signal, no probe).
    for h in [428u32, 976] {
        let gif_over = encode_gif_rgba8(8192, h, [64, 128, 192, 255]);
        let run = run_worker_measured(3, &gif_over, (800, 600));
        assert_eq!(
            run.status.code(),
            Some(1),
            "GIF 8192x{h} should exit 1 cleanly"
        );
        assert!(
            run.response.is_empty(),
            "GIF 8192x{h} should refuse before probe"
        );
    }

    let webp_fit = encode_webp_rgba8(8192, 427, [64, 128, 192, 255]);
    let run = run_worker_measured(4, &webp_fit, (800, 600));
    assert!(run.status.success(), "WebP lossless 8192x427 failed");
    assert_eq!(header(&run.response[..20]), [8192, 427, 800, 41, 3200]);

    for h in [428u32, 976] {
        let webp_over = encode_webp_rgba8(8192, h, [64, 128, 192, 255]);
        let run = run_worker_measured(4, &webp_over, (800, 600));
        assert_eq!(
            run.status.code(),
            Some(1),
            "WebP 8192x{h} should exit 1 cleanly"
        );
        assert!(
            run.response.is_empty(),
            "WebP 8192x{h} should refuse before probe"
        );
    }
}

#[test]
fn output_capped_at_two_million_pixels_with_checked_four_byte_storage() {
    let png = encode_png_rgb8(4000, 2000, [10, 20, 30]);
    let run = run_worker_measured(2, &png, (4000, 2000));
    assert!(run.status.success(), "4000x2000 PNG failed");
    assert_eq!(header(&run.response[..20]), [4000, 2000, 2000, 1000, 8000]);
    assert_eq!(run.response.len(), 20 + 2_000_000 * 4);

    for (code, name, bytes) in [
        (
            3u32,
            "GIF 3500x1000",
            encode_gif_rgba8(3500, 1000, [10, 20, 30, 255]),
        ),
        (
            4u32,
            "WebP 3500x1000",
            encode_webp_rgba8(3500, 1000, [10, 20, 30, 255]),
        ),
    ] {
        let run = run_worker_measured(code, &bytes, (3500, 1000));
        assert!(run.status.success(), "{name} failed");
        let hdr = header(&run.response[..20]);
        assert_eq!((hdr[0], hdr[1]), (3500, 1000));
        let (out_w, out_h, stride) = (hdr[2], hdr[3], hdr[4]);
        assert!(
            out_w * out_h <= 2_000_000,
            "{name} exceeded 2M output pixels: {out_w}x{out_h}"
        );
        assert_eq!(stride, out_w * 4);
        assert_eq!(run.response.len(), 20 + (out_w * out_h * 4) as usize);
    }
}

#[test]
fn just_over_each_picture_limit_is_refused_cleanly() {
    // 1. Over 8 MiB inflated entry limit.
    let mut over_entry = vec![0u8; MAX_IMAGE_BYTES + 1];
    over_entry[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    let run = run_worker_measured(2, &over_entry, (800, 600));
    assert!(!run.status.success());
    assert!(run.response.is_empty());

    // 2. Width > 8192 (8193x1).
    let over_w = encode_png_rgb8(8193, 1, [10, 20, 30]);
    let run = run_worker_measured(2, &over_w, (800, 600));
    assert!(!run.status.success());
    assert!(run.response.is_empty());

    // 3. Height > 8192 (1x8193).
    let over_h = encode_png_rgb8(1, 8193, [10, 20, 30]);
    let run = run_worker_measured(2, &over_h, (800, 600));
    assert!(!run.status.success());
    assert!(run.response.is_empty());

    // 4. Source pixels > 8,000,000 with both edges <= 8192 (4001x2000 = 8,002,000).
    let over_px = encode_png_rgb8(4001, 2000, [10, 20, 30]);
    let run = run_worker_measured(2, &over_px, (800, 600));
    assert!(!run.status.success());
    assert!(run.response.is_empty());

    // 5. 16-bit RGBA PNG under 8M source pixels (2500x2000 = 5M px) whose 40 MB raw buffer
    // exceeds the 32 MiB scratch cap: probed dimensions are reported, then refused before alloc.
    let over_scratch = encode_png_rgba16(2500, 2000, [0x8000, 0x4000, 0x2000, 0xffff]);
    let run = run_worker_measured(2, &over_scratch, (800, 600));
    assert!(!run.status.success());
    assert_eq!(header(&run.response), [2500, 2000]);
}

#[test]
fn hostile_pictures_bomb_truncated_animated_cmyk_16bit_and_type_mismatch() {
    // 1. Decompression bomb: tiny PNG declaring 8192x8192 (67M px / 256 MiB raw RGBA)
    // with a valid IHDR CRC32 so refusal comes from the pixel limit, not a CRC error.
    let bomb = png_bomb_8192x8192();
    let probed = image::ImageReader::with_format(Cursor::new(&bomb), image::ImageFormat::Png)
        .into_dimensions()
        .expect("bomb IHDR CRC32 must be valid so PNG header parses cleanly");
    assert_eq!(probed, (8192, 8192));
    let run = run_worker_measured(2, &bomb, (800, 600));
    assert_eq!(run.status.code(), Some(1));
    assert!(run.response.is_empty());
    assert!(run.elapsed < Duration::from_millis(500));

    // 2. Truncated PNG and truncated JPEG.
    let full_png = encode_png_rgb8(128, 128, [1, 2, 3]);
    let run = run_worker_measured(2, &full_png[..full_png.len() / 2], (128, 128));
    assert!(!run.status.success());
    let full_jpeg = encode_jpeg_rgb8(128, 128, [1, 2, 3]);
    let run = run_worker_measured(1, &full_jpeg[..full_jpeg.len() / 2], (128, 128));
    assert!(!run.status.success());

    // 3. Animated GIF: 4 frames of distinct solid colors; worker decodes frame 0 only.
    let mut anim_gif = Vec::new();
    GifEncoder::new(&mut anim_gif)
        .encode_frames([
            Frame::new(RgbaImage::from_raw(16, 16, [255, 0, 0, 255].repeat(256)).unwrap()),
            Frame::new(RgbaImage::from_raw(16, 16, [0, 255, 0, 255].repeat(256)).unwrap()),
            Frame::new(RgbaImage::from_raw(16, 16, [0, 0, 255, 255].repeat(256)).unwrap()),
            Frame::new(RgbaImage::from_raw(16, 16, [255, 255, 0, 255].repeat(256)).unwrap()),
        ])
        .unwrap();
    let run = run_worker_measured(3, &anim_gif, (16, 16));
    assert!(run.status.success());
    assert_eq!(header(&run.response[..20]), [16, 16, 16, 16, 64]);
    assert_eq!(&run.response[20..24], &[255, 0, 0, 255]);

    // 4. CMYK JPEG: zune-jpeg converts Adobe CMYK red to RGB8 red cleanly.
    let run = run_worker_measured(1, CMYK_JPEG_RED_8X8, (8, 8));
    assert!(run.status.success(), "CMYK JPEG failed");
    assert_eq!(header(&run.response[..20]), [8, 8, 8, 8, 32]);
    let px = &run.response[20..24];
    assert!(
        px[0] >= 253 && px[1] <= 2 && px[2] <= 2 && px[3] == 255,
        "CMYK pixel: {px:?}"
    );

    // 5. 16-bit PNG (L16 and Rgba16) within scratch budget.
    let png_l16 = encode_png_l16(32, 32, 0xab12);
    let run = run_worker_measured(2, &png_l16, (32, 32));
    assert!(run.status.success(), "16-bit L16 PNG failed");
    assert_eq!(&run.response[20..24], &[0xab, 0xab, 0xab, 255]);

    let png_rgba16 = encode_png_rgba16(32, 32, [0xc010, 0x4020, 0x2030, 0x8040]);
    let run = run_worker_measured(2, &png_rgba16, (32, 32));
    assert!(run.status.success(), "16-bit Rgba16 PNG failed");
    assert_eq!(&run.response[20..24], &[0xc0, 0x40, 0x20, 0x80]);

    // 6. Media type mismatches across all four codecs.
    let webp = encode_webp_rgba8(8, 8, [10, 20, 30, 255]);
    assert_eq!(worker(1, &full_png, (64, 64)), (false, vec![])); // PNG sent as JPEG
    assert_eq!(worker(2, &full_jpeg, (64, 64)), (false, vec![])); // JPEG sent as PNG
    assert_eq!(worker(3, &webp, (64, 64)), (false, vec![])); // WebP sent as GIF
    assert_eq!(worker(4, &anim_gif, (64, 64)), (false, vec![])); // GIF sent as WebP
}

/// Builds a valid, decodable GIF with logical screen `w x h` and a cropped
/// first frame `(left=1, top=0, width=w-1, height=h)` encoded with uncompressed
/// 9-bit LZW literal codes (clear code every 254 pixels) so the compressed
/// payload is ~1.13 bytes/pixel (~3.95 MiB for 3500x1000).
fn encode_gif_incompressible_cropped(w: u16, h: u16) -> Vec<u8> {
    let fw = w - 1;
    let total_pixels = usize::from(fw) * usize::from(h);
    let mut out = Vec::with_capacity(total_pixels + total_pixels / 6 + 1024);
    // Header + Logical Screen Descriptor (256-color global palette).
    out.extend_from_slice(b"GIF89a");
    out.extend_from_slice(&w.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.push(0xf7); // GCT flag, color res 8, size = 2^(7+1) = 256
    out.push(0); // bg color index
    out.push(0); // pixel aspect ratio
    // 256-entry RGB global color table.
    for i in 0..=255u8 {
        out.extend_from_slice(&[i, i.wrapping_mul(3), i.wrapping_mul(7)]);
    }
    // Image Descriptor: cropped to left=1, top=0, width=fw, height=h.
    out.push(0x2c);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&fw.to_le_bytes());
    out.extend_from_slice(&h.to_le_bytes());
    out.push(0x00); // no local color table, not interlaced
    // LZW Minimum Code Size = 8 (9-bit codes while <= 254 symbols follow each clear code).
    out.push(8);

    let mut sub_block = Vec::with_capacity(255);
    let mut bit_buf: u32 = 0;
    let mut bit_count: u32 = 0;
    let mut emit_code = |code: u16, out: &mut Vec<u8>| {
        bit_buf |= u32::from(code) << bit_count;
        bit_count += 9;
        while bit_count >= 8 {
            sub_block.push((bit_buf & 0xff) as u8);
            bit_buf >>= 8;
            bit_count -= 8;
            if sub_block.len() == 255 {
                out.push(255);
                out.extend_from_slice(&sub_block);
                sub_block.clear();
            }
        }
    };

    const CLEAR: u16 = 256;
    const EOI: u16 = 257;
    let mut emitted = 0usize;
    let mut state: u32 = 0x1234_5678;
    while emitted < total_pixels {
        emit_code(CLEAR, &mut out);
        let chunk = (total_pixels - emitted).min(254);
        for _ in 0..chunk {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            emit_code(((state >> 24) & 0xff) as u16, &mut out);
        }
        emitted += chunk;
    }
    emit_code(EOI, &mut out);
    if bit_count > 0 {
        sub_block.push((bit_buf & 0xff) as u8);
    }
    if !sub_block.is_empty() {
        out.push(sub_block.len() as u8);
        out.extend_from_slice(&sub_block);
    }
    out.push(0x00); // block terminator
    out.push(0x3b); // GIF trailer
    out
}

/// Inserts valid GIF comment extension blocks before the trailer to pad a valid
/// GIF to at least `target_len` bytes.
fn pad_gif_with_comments(mut gif: Vec<u8>, target_len: usize) -> Vec<u8> {
    assert_eq!(gif.pop(), Some(0x3b), "GIF must end with trailer");
    if gif.len() + 1 < target_len {
        gif.push(0x21); // Extension Introducer
        gif.push(0xfe); // Comment Label
        while gif.len() + 2 < target_len {
            let chunk = (target_len - gif.len() - 2).min(255);
            gif.push(chunk as u8);
            gif.resize(gif.len() + chunk, b'x');
        }
        gif.push(0x00); // block terminator
    }
    gif.push(0x3b); // GIF trailer
    gif
}

#[test]
fn large_incompressible_gif_near_cap_is_refused_cleanly_never_killed() {
    // 3500x1000 logical screen with 3499x1000 cropped frame and ~3.95 MiB
    // incompressible LZW stream: 8 * 3.5M + input + overhead > 32 MiB SCRATCH.
    let large_gif = encode_gif_incompressible_cropped(3500, 1000);
    assert!(
        large_gif.len() > 3_900_000 && large_gif.len() <= MAX_IMAGE_BYTES,
        "unexpected incompressible GIF size: {}",
        large_gif.len()
    );
    let run = run_worker_measured(3, &large_gif, (800, 600));
    assert_eq!(
        run.status.code(),
        Some(1),
        "large incompressible GIF near 3.5M cap must exit 1 cleanly, not be killed: {:?}",
        run.status
    );
    assert!(
        run.response.is_empty(),
        "refused GIF must not emit probe bytes"
    );

    // A cropped 3500x1000 GIF whose input size fits within the remaining scratch
    // headroom (1.3 MB < 32 MiB - 28M - 4 MiB overhead) still decodes cleanly.
    let fitting_gif = pad_gif_with_comments(
        encode_gif_cropped_rgba8(3500, 1000, [64, 128, 192, 255]),
        1_300_000,
    );
    let run = run_worker_measured(3, &fitting_gif, (800, 600));
    assert!(
        run.status.success(),
        "cropped 3500x1000 GIF inside scratch headroom failed: {:?}",
        run.status
    );
    assert_eq!(header(&run.response[..20]), [3500, 1000, 800, 228, 3200]);
}

/// Run with: `cargo test --test epub_pictures print_picture_budget_table -- --ignored --nocapture`
#[test]
#[ignore]
fn print_picture_budget_table() {
    let mut over_entry = vec![0u8; MAX_IMAGE_BYTES + 1];
    over_entry[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");

    let bomb = png_bomb_8192x8192();

    let full_png = encode_png_rgb8(256, 256, [1, 2, 3]);
    let full_jpeg = encode_jpeg_rgb8(256, 256, [1, 2, 3]);
    let mut anim_gif = Vec::new();
    GifEncoder::new(&mut anim_gif)
        .encode_frames([
            Frame::new(RgbaImage::from_raw(64, 64, [255, 0, 0, 255].repeat(4096)).unwrap()),
            Frame::new(RgbaImage::from_raw(64, 64, [0, 255, 0, 255].repeat(4096)).unwrap()),
            Frame::new(RgbaImage::from_raw(64, 64, [0, 0, 255, 255].repeat(4096)).unwrap()),
            Frame::new(RgbaImage::from_raw(64, 64, [255, 255, 0, 255].repeat(4096)).unwrap()),
        ])
        .unwrap();

    type Case = (&'static str, u32, Vec<u8>, (u32, u32));
    let cases: Vec<Case> = vec![
        (
            "PNG RGB8 8192x976",
            2,
            encode_png_rgb8(8192, 976, [64, 128, 192]),
            (800, 600),
        ),
        (
            "PNG RGBA8 8192x976",
            2,
            encode_png_rgba8(8192, 976, [64, 128, 192, 255]),
            (800, 600),
        ),
        (
            "PNG RGB8 1x8192",
            2,
            encode_png_rgb8(1, 8192, [32, 64, 96]),
            (800, 600),
        ),
        (
            "JPEG RGB8 8192x976",
            1,
            encode_jpeg_rgb8(8192, 976, [64, 128, 192]),
            (800, 600),
        ),
        (
            "GIF full 8192x427 (3.5M)",
            3,
            encode_gif_rgba8(8192, 427, [64, 128, 192, 255]),
            (800, 600),
        ),
        (
            "GIF cropped 8192x427 (3.5M)",
            3,
            encode_gif_cropped_rgba8(8192, 427, [64, 128, 192, 255]),
            (800, 600),
        ),
        (
            "GIF 8192x976 (>3.5M)",
            3,
            encode_gif_rgba8(8192, 976, [64, 128, 192, 255]),
            (800, 600),
        ),
        (
            "WebP lossless 8192x427 (3.5M)",
            4,
            encode_webp_rgba8(8192, 427, [64, 128, 192, 255]),
            (800, 600),
        ),
        (
            "WebP lossless 8192x976",
            4,
            encode_webp_rgba8(8192, 976, [64, 128, 192, 255]),
            (800, 600),
        ),
        (
            "PNG RGB8 4000x2000 (2M out)",
            2,
            encode_png_rgb8(4000, 2000, [10, 20, 30]),
            (4000, 2000),
        ),
        ("Entry 8MiB+1", 2, over_entry, (800, 600)),
        (
            "PNG 8193x1 (>edge)",
            2,
            encode_png_rgb8(8193, 1, [10, 20, 30]),
            (800, 600),
        ),
        (
            "PNG 1x8193 (>edge)",
            2,
            encode_png_rgb8(1, 8193, [10, 20, 30]),
            (800, 600),
        ),
        (
            "PNG 4001x2000 (>8M px)",
            2,
            encode_png_rgb8(4001, 2000, [10, 20, 30]),
            (800, 600),
        ),
        (
            "16-bit Rgba16 2500x2000 (>32MiB)",
            2,
            encode_png_rgba16(2500, 2000, [0x8000, 0x4000, 0x2000, 0xffff]),
            (800, 600),
        ),
        ("Bomb PNG 8192x8192", 2, bomb, (800, 600)),
        (
            "Truncated PNG",
            2,
            full_png[..full_png.len() / 2].to_vec(),
            (256, 256),
        ),
        (
            "Truncated JPEG",
            1,
            full_jpeg[..full_jpeg.len() / 2].to_vec(),
            (256, 256),
        ),
        ("Animated GIF 4f", 3, anim_gif, (64, 64)),
        ("CMYK JPEG 8x8", 1, CMYK_JPEG_RED_8X8.to_vec(), (8, 8)),
        (
            "16-bit PNG L16 256x256",
            2,
            encode_png_l16(256, 256, 0xab12),
            (256, 256),
        ),
        (
            "16-bit PNG Rgba16 256x256",
            2,
            encode_png_rgba16(256, 256, [0xc010, 0x4020, 0x2030, 0x8040]),
            (256, 256),
        ),
        ("Mismatch PNG-as-JPEG", 1, full_png, (256, 256)),
    ];

    println!(
        "{:<34} {:>9} {:>8} {:>9} {:>10}",
        "Case", "InBytes", "Status", "TimeMs", "VmHWM_MiB"
    );
    for (name, code, data, bounds) in cases {
        let run = run_worker_measured(code, &data, bounds);
        let status = if run.status.success() {
            "ok".to_string()
        } else {
            format!("{}", run.status)
        };
        println!(
            "{:<34} {:>9} {:>8} {:>9.1} {:>10}",
            name,
            data.len(),
            status,
            run.elapsed.as_secs_f64() * 1000.0,
            format_vmhwm_mib(run.vmhwm_kib)
        );
    }
}

fn format_vmhwm_mib(peak: Option<u64>) -> String {
    match peak {
        Some(kib) => format!("{:.2}", kib as f64 / 1024.0),
        None => "n/a".to_string(),
    }
}

#[test]
fn rc36_cr214_057() {
    assert_eq!(format_vmhwm_mib(None), "n/a");
    assert_eq!(format_vmhwm_mib(Some(2048)), "2.00");
}
