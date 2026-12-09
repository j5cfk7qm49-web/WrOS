#![cfg(target_os = "linux")]

use std::io::{Read, Write};
use std::process::{Command, Stdio};

use image::codecs::{gif::GifEncoder, jpeg::JpegEncoder, png::PngEncoder, webp::WebPEncoder};
use image::{ExtendedColorType, Frame, ImageEncoder, RgbaImage};

fn worker(format: u32, bytes: &[u8], bound: (u32, u32)) -> (bool, Vec<u8>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_wros-epub-picture"))
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut request = child.stdin.take().unwrap();
    for word in [
        std::process::id(),
        format,
        bound.0,
        bound.1,
        bytes.len() as u32,
    ] {
        request.write_all(&word.to_le_bytes()).unwrap();
    }
    request.write_all(bytes).unwrap();
    drop(request);
    let mut response = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut response)
        .unwrap();
    (child.wait().unwrap().success(), response)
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
