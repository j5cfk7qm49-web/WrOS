//! The helper as the app starts it: its own process, spoken to over a socket.
#![cfg(target_os = "linux")]
#![expect(
    clippy::unwrap_used,
    reason = "a helper that cannot be spoken to fails the test"
)]

#[allow(dead_code)]
#[path = "../../../src/page_worker/protocol.rs"]
mod protocol;

use protocol::*;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Helper(Child, UnixStream);

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Helper {
    fn start() -> Helper {
        let (ours, theirs) = UnixStream::pair().unwrap();
        ours.set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_wros-page"))
            .env_clear()
            .current_dir("/")
            .stdin(OwnedFd::from(theirs))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut helper = Helper(child, ours);
        write_words(&mut helper.1, &[VERSION, std::process::id()]).unwrap();
        helper
    }

    fn ask(&mut self, words: [u32; 5], what: u32, more: &[u8]) -> (u32, Vec<u8>, u32) {
        let [a, b, c, d, e] = words;
        write_words(&mut self.1, &[VERSION, what, a, b, c, d, e]).unwrap();
        self.1.write_all(more).unwrap();
        let [version, about, went, len, kib]: Told = read_words(&mut self.1).unwrap();
        assert_eq!((version, about), (VERSION, what));
        let mut bytes = vec![0; len as usize];
        self.1.read_exact(&mut bytes).unwrap();
        (went, bytes, kib)
    }

    fn lay_out(&mut self, typst: &str) -> (u32, Vec<u8>, u32) {
        let len = typst.len() as u32;
        self.ask([len, 0, 0, 0, 0], LAY_OUT, typst.as_bytes())
    }
}

const PAGE: &str = "#set page(width: 100pt, height: 60pt, margin: 10pt)\n#par[#\"Low tide.\"]\n";

#[test]
fn it_answers_with_places_and_pictures() {
    let mut helper = Helper::start();
    let (went, bytes, kib) = helper.lay_out(PAGE);
    assert_eq!(went, FINE);
    let words: Vec<u32> = (bytes.as_chunks::<4>().0.iter())
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    assert_eq!(words[0], 1, "one page");
    assert_eq!(f32::from_bits(words[1]), 100.0);
    assert_eq!(words[4], 9, "nine letters");
    assert_eq!(words.len(), 5 + 9 * LETTER_WORDS);
    assert!(kib > 1024, "{kib}");

    let sides = 200 << 16 | 120;
    let (went, pixels, _) = helper.ask([0, 2f32.to_bits(), 0, 0, sides], DRAW, &[]);
    assert_eq!((went, pixels.len()), (FINE, 200 * 120 * 4));
    assert!(pixels.as_chunks::<4>().0.iter().any(|p| p[0] < 60));
    let (went, nothing, _) = helper.ask([4, 2f32.to_bits(), 0, 0, sides], DRAW, &[]);
    assert_eq!((went, nothing.len()), (REFUSED, 0));
}

#[test]
fn it_reads_no_files_and_outlives_a_mistake() {
    let mut helper = Helper::start();
    for bad in ["#read(\"/etc/hostname\")", "#let", "#panic()"] {
        let (went, why, _) = helper.lay_out(bad);
        assert_eq!(went, UNREADABLE, "{bad}");
        assert!(!why.is_empty() && why.len() <= MAX_SAYS, "{bad}");
    }
    assert_eq!(helper.lay_out(PAGE).0, FINE);
}

/// Ten photos from a good camera need more room than the helper has, at their
/// full size. The page shows them much smaller.
#[test]
fn a_chapter_full_of_large_photos_is_laid_out_and_drawn() {
    let mut photo = std::io::Cursor::new(Vec::new());
    let red = image::Rgb([200_u8, 30, 30]);
    image::RgbImage::from_pixel(8000, 6000, red)
        .write_to(&mut photo, image::ImageFormat::Png)
        .unwrap();
    let photo = photo.into_inner();
    let mut helper = Helper::start();
    let mut chapter = "#set page(width: 100pt, height: 100pt, margin: 10pt)\n".to_string();
    for n in 0..10 {
        let name = format!("{n}.png");
        let mut both = name.clone().into_bytes();
        both.extend(&photo);
        // Each is a picture of its own.
        both.push(n);
        let words = [name.len() as u32, photo.len() as u32 + 1, 0, 0, 0];
        assert_eq!(helper.ask(words, PICTURE, &both).0, FINE);
        chapter.push_str(&format!("#image(\"{name}\", width: 80pt, height: 60pt)\n"));
    }
    let (went, bytes, kib) = helper.lay_out(&chapter);
    assert_eq!(went, FINE, "{}", String::from_utf8_lossy(&bytes));
    for page in 0..10 {
        let sides = 200 << 16 | 200;
        let (went, pixels, _) = helper.ask([page, 2f32.to_bits(), 0, 0, sides], DRAW, &[]);
        assert_eq!(went, FINE);
        let middle = &pixels[(80 * 200 + 100) * 4..][..3];
        assert_eq!(middle, [200, 30, 30], "page {page}");
    }
    assert!(kib < 500 * 1024, "{kib} KiB");
}

/// Whatever is in a page, the process that lays it out can do next to nothing.
#[test]
fn it_is_shut_in_once_it_answers() {
    let mut helper = Helper::start();
    assert_eq!(helper.lay_out(PAGE).0, FINE);
    let said = std::fs::read_to_string(format!("/proc/{}/status", helper.0.id())).unwrap();
    let value = |name: &str| {
        let line = said.lines().find_map(|l| l.strip_prefix(name));
        line.unwrap().trim_start_matches(':').trim().to_string()
    };
    assert_eq!(value("Seccomp"), "2", "only the calls on its list");
    assert_eq!(value("NoNewPrivs"), "1");
}

#[test]
fn a_long_book_of_changes_stays_within_bounds() {
    let mut helper = Helper::start();
    let mut most = 0;
    for n in 0..60 {
        let mut chapter = PAGE.to_string();
        for paragraph in 0..80 {
            let words = "The rain had stopped an hour before. ".repeat(6);
            chapter.push_str(&format!("#par[#\"{paragraph} {words}\"]\n"));
        }
        chapter.push_str(&format!("#par[#\"{}\"]\n", "a".repeat(n)));
        let (went, _, kib) = helper.lay_out(&chapter);
        assert_eq!(went, FINE);
        most = most.max(kib);
    }
    assert!(most < 600 * 1024, "{most} KiB");
}
