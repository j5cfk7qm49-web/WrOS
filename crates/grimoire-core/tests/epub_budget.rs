//! HP Stream (4 GB Gemini Lake) memory and wall-time budget measurements and guards
//! for `grimoire_core::epub`.
//!
//! Lives in its own integration-test binary so the counting [`GlobalAlloc`] never
//! interferes with parallel unit tests in `grimoire-core`. Every test acquires
//! [`SERIAL`] so measurements remain isolated even without `--test-threads=1`.
//!
//! Run the standing budget guards:
//!   `cargo test -p grimoire-core --test epub_budget`
//!
//! Run the full diagnostic measurement table (including layout failure thresholds and VmHWM):
//!   `cargo test -p grimoire-core --test epub_budget -- --ignored --nocapture --test-threads=1`

#![cfg(test)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::mem::size_of;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use grimoire_core::epub::limits::{
    MAX_BOOK_SCAN_BYTES, MAX_IMAGE_BYTES, MAX_LAYOUT_MEMORY_BYTES, MAX_LINKS_AND_IDS,
    MAX_SPINE_ITEMS, MAX_TABLE_CELLS,
};
use grimoire_core::epub::reading::{self, MAX_HITS};
use grimoire_core::epub::{
    CellMapping, ChapterLayout, ChapterStream, DisplayLine, DisplaySpan, EpubError, EpubReader,
    LayoutOptions, LimitKind, LogicalPosition, NodeAnchor, parse_xhtml_chapter, reading_measure,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

// ---------------------------------------------------------------------------
// Counting GlobalAlloc
// ---------------------------------------------------------------------------

struct CountingAlloc;

static CURRENT_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

fn record_alloc(size: usize) {
    let prev = CURRENT_BYTES.fetch_add(size, Ordering::Relaxed);
    let now = prev.saturating_add(size);
    PEAK_BYTES.fetch_max(now, Ordering::Relaxed);
}

fn record_dealloc(size: usize) {
    CURRENT_BYTES.fetch_sub(size, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record_dealloc(layout.size());
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size());
        }
        ptr
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            if new_size >= layout.size() {
                record_alloc(new_size - layout.size());
            } else {
                record_dealloc(layout.size() - new_size);
            }
        }
        new_ptr
    }
}

fn current_bytes() -> usize {
    CURRENT_BYTES.load(Ordering::SeqCst)
}

fn reset_peak() -> usize {
    let cur = current_bytes();
    PEAK_BYTES.store(cur, Ordering::SeqCst);
    cur
}

fn peak_bytes() -> usize {
    PEAK_BYTES.load(Ordering::SeqCst)
}

fn vm_hwm_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

static SERIAL: Mutex<()> = Mutex::new(());

// HP Stream design budgets (from docs/superpowers/specs/2026-12-04-epub-reader-and-side-by-side-design.md).
const MIB: usize = 1024 * 1024;
const RETAINED_BUDGET: usize = 16 * MIB;
const TRANSIENT_BUDGET: usize = 16 * MIB;
const CHAPTER_PARSE_WALL_BUDGET: Duration = Duration::from_secs(5);
const FULL_SEARCH_WALL_BUDGET: Duration = Duration::from_secs(30);
/// 1366x768 at 8x16 Unifont cells = 170x48 full screen, 85x48 in a 50:50 split.
const FULL_SCREEN_COLS: usize = 170;
const SPLIT_SCREEN_COLS: usize = 85;

fn fmt_mib(bytes: usize) -> String {
    format!("{:.2} MiB ({bytes} B)", bytes as f64 / MIB as f64)
}

// ---------------------------------------------------------------------------
// Pure-Rust EPUB builders (streamed straight to a temporary File)
// ---------------------------------------------------------------------------

const CONTAINER_XML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;

fn start_epub_file() -> (File, ZipWriter<File>) {
    let file = tempfile::tempfile().expect("tempfile");
    let mut zw = ZipWriter::new(file.try_clone().expect("clone tempfile"));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zw.start_file("mimetype", stored).unwrap();
    zw.write_all(b"application/epub+zip").unwrap();
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zw.start_file("META-INF/container.xml", deflated).unwrap();
    zw.write_all(CONTAINER_XML).unwrap();
    (file, zw)
}

/// Build a realistic large novel: 400 chapters of ~30 KiB prose each (~12 MiB uncompressed).
fn build_realistic_novel() -> File {
    let (mut file, mut zw) = start_epub_file();
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let chapter_count = 400usize;

    let mut opf = String::with_capacity(64 * 1024);
    opf.push_str(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:budget-novel-400</dc:identifier>
    <dc:title>The Long Estuary</dc:title>
    <dc:creator>Mira Rao</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
"#,
    );
    for i in 0..chapter_count {
        opf.push_str(&format!(
            "    <item id=\"c{i}\" href=\"c{i}.xhtml\" media-type=\"application/xhtml+xml\"/>\n"
        ));
    }
    opf.push_str("  </manifest>\n  <spine>\n");
    for i in 0..chapter_count {
        opf.push_str(&format!("    <itemref idref=\"c{i}\"/>\n"));
    }
    opf.push_str("  </spine>\n</package>\n");
    zw.start_file("OEBPS/content.opf", deflated).unwrap();
    zw.write_all(opf.as_bytes()).unwrap();

    let mut nav = String::with_capacity(32 * 1024);
    nav.push_str(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
"#,
    );
    for i in 0..chapter_count {
        nav.push_str(&format!(
            "<li><a href=\"c{i}.xhtml\">Chapter {}</a></li>\n",
            i + 1
        ));
    }
    nav.push_str("</ol></nav></body></html>\n");
    zw.start_file("OEBPS/nav.xhtml", deflated).unwrap();
    zw.write_all(nav.as_bytes()).unwrap();

    // ~245 B per paragraph * 125 paragraphs = ~30.6 KiB XHTML (~29.7 KiB text) per chapter.
    let para = "<p>The tide moved slowly along the shingle bank while the lantern hung steady above the timber jetty, casting a pale amber strip across the dark water as gulls wheeled in the cold mist and the ferry bell rang twice from the far headland.</p>\n";
    let mut base_body = String::with_capacity(31 * 1024);
    for _ in 0..125 {
        base_body.push_str(para);
    }

    for i in 0..chapter_count {
        zw.start_file(format!("OEBPS/c{i}.xhtml"), deflated)
            .unwrap();
        let header = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>Chapter {}</h1>\n",
            i + 1
        );
        zw.write_all(header.as_bytes()).unwrap();
        zw.write_all(base_body.as_bytes()).unwrap();
        if i == chapter_count - 1 {
            zw.write_all(b"<p>At the very end they found the quicksilverestuary beacon.</p>\n")
                .unwrap();
        }
        zw.write_all(b"</body></html>\n").unwrap();
    }

    zw.finish().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file
}

/// Build a valid minimal PNG with 8192x8192 IHDR dimensions padded with a valid
/// ancillary `tEXt` chunk to `target_bytes` (near 8 MiB).
fn build_8192_png(target_bytes: usize) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }
    fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let crc = crc32(&out[start..]);
        out.extend_from_slice(&crc.to_be_bytes());
    }

    let mut out = Vec::with_capacity(target_bytes);
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&8192u32.to_be_bytes());
    ihdr.extend_from_slice(&8192u32.to_be_bytes());
    ihdr.extend_from_slice(&[1, 0, 0, 0, 0]);
    push_chunk(&mut out, b"IHDR", &ihdr);
    push_chunk(
        &mut out,
        b"IDAT",
        &[
            0x78, 0x01, 0x01, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x01,
        ],
    );
    let overhead = out.len() + 12 + 12;
    if target_bytes > overhead {
        let pad_len = target_bytes - overhead;
        let mut text = vec![b'A'; pad_len];
        if pad_len >= 4 {
            text[0] = b'p';
            text[1] = b'a';
            text[2] = b'd';
            text[3] = 0;
        }
        push_chunk(&mut out, b"tEXt", &text);
    }
    push_chunk(&mut out, b"IEND", &[]);
    out
}

/// Build a worst-case EPUB at the reader's limits:
/// - 2,048 spine items (`MAX_SPINE_ITEMS`)
/// - Chapter 0: near 2 MiB XHTML (~1.84 MiB) and near 4 MiB normalized bytes (~3.8 MiB)
/// - Chapter 1: 1,024-cell table (`MAX_TABLE_CELLS`)
/// - Chapter 2: 8,192 links and ids (`MAX_LINKS_AND_IDS`)
/// - Chapter 3: near 2 MiB plain prose XHTML (~1.90 MiB)
/// - Chapters 4..2047: small chapters, with target search word in chapter 2047
/// - Image `OEBPS/big.png`: 8192x8192 PNG just under 8 MiB (`MAX_IMAGE_BYTES`)
fn build_limits_book() -> File {
    let (mut file, mut zw) = start_epub_file();
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut opf = String::with_capacity(256 * 1024);
    opf.push_str(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:budget-limits-2048</dc:identifier>
    <dc:title>Limits Stress Book</dc:title>
    <dc:creator>Stress Author</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="img0" href="big.png" media-type="image/png"/>
"#,
    );
    for i in 0..MAX_SPINE_ITEMS {
        opf.push_str(&format!(
            "    <item id=\"i{i}\" href=\"c{i}.xhtml\" media-type=\"application/xhtml+xml\"/>\n"
        ));
    }
    opf.push_str("  </manifest>\n  <spine>\n");
    for i in 0..MAX_SPINE_ITEMS {
        opf.push_str(&format!("    <itemref idref=\"i{i}\"/>\n"));
    }
    opf.push_str("  </spine>\n</package>\n");
    assert!(opf.len() < 512 * 1024, "OPF size {}", opf.len());
    zw.start_file("OEBPS/content.opf", deflated).unwrap();
    zw.write_all(opf.as_bytes()).unwrap();

    let mut nav = String::with_capacity(128 * 1024);
    nav.push_str(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body><nav epub:type="toc"><ol>
"#,
    );
    for i in 0..MAX_SPINE_ITEMS {
        nav.push_str(&format!("<li><a href=\"c{i}.xhtml\">Ch {i}</a></li>\n"));
    }
    nav.push_str("</ol></nav></body></html>\n");
    assert!(nav.len() < 512 * 1024, "nav size {}", nav.len());
    zw.start_file("OEBPS/nav.xhtml", deflated).unwrap();
    zw.write_all(nav.as_bytes()).unwrap();

    let big_png = build_8192_png(MAX_IMAGE_BYTES - 4096);
    zw.start_file("OEBPS/big.png", deflated).unwrap();
    zw.write_all(&big_png).unwrap();
    drop(big_png);

    // Chapter 0: near 2 MiB XHTML (~1.84 MiB) and near 4 MiB normalized bytes (~3.8 MiB).
    {
        zw.start_file("OEBPS/c0.xhtml", deflated).unwrap();
        zw.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>Heavy Chapter</h1>\n").unwrap();
        let line = "<p>Waves rolled steadily against the stone breakwater while <em>lanterns</em> flickered along the timber quay and distant harbor bells marked the slow turn of the evening tide across the grey estuary flats, salt marshes, and quiet moorings beyond the northern lighthouse point where small fishing boats waited for the pale dawn mist to lift over the outer channel and reveal the low dark line of the headland, the old watchtower, the shingle spit, and the weathered sea wall standing firm against the autumn swell.</p>\n";
        for _ in 0..3_600 {
            zw.write_all(line.as_bytes()).unwrap();
        }
        zw.write_all(b"</body></html>\n").unwrap();
    }

    // Chapter 1: 1,024-cell table (128 rows x 8 cols = 1,024 cells exact).
    {
        let cols = 8usize;
        let body_rows = (MAX_TABLE_CELLS / cols) - 1;
        zw.start_file("OEBPS/c1.xhtml", deflated).unwrap();
        zw.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>Max Table</h1><table><thead><tr>").unwrap();
        for c in 0..cols {
            zw.write_all(format!("<th>Col {c}</th>").as_bytes())
                .unwrap();
        }
        zw.write_all(b"</tr></thead><tbody>\n").unwrap();
        for r in 0..body_rows {
            zw.write_all(b"<tr>").unwrap();
            for c in 0..cols {
                zw.write_all(format!("<td>Row {r} Cell {c} data value</td>").as_bytes())
                    .unwrap();
            }
            zw.write_all(b"</tr>\n").unwrap();
        }
        zw.write_all(b"</tbody></table></body></html>\n").unwrap();
    }

    // Chapter 2: 8,192 links and ids (4,096 ids + 4,096 links = 8,192 exact).
    {
        zw.start_file("OEBPS/c2.xhtml", deflated).unwrap();
        zw.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>Max Links and IDs</h1>\n").unwrap();
        for k in 0..(MAX_LINKS_AND_IDS / 2) {
            zw.write_all(
                format!("<p id=\"a{k}\"><a href=\"#a{k}\">Link target {k}</a></p>\n").as_bytes(),
            )
            .unwrap();
        }
        zw.write_all(b"</body></html>\n").unwrap();
    }

    // Chapter 3: near 2 MiB plain prose XHTML (~1.90 MiB, minimal tags).
    {
        zw.start_file("OEBPS/c3.xhtml", deflated).unwrap();
        zw.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>Plain 2 MiB Prose</h1>\n").unwrap();
        let para = format!(
            "<p>{}</p>\n",
            "Estuary tide and quiet harbor wind. ".repeat(50)
        );
        for _ in 0..1_100 {
            zw.write_all(para.as_bytes()).unwrap();
        }
        zw.write_all(b"</body></html>\n").unwrap();
    }

    // Chapters 4..2048: small chapters with target search word in chapter 2047.
    for i in 4..MAX_SPINE_ITEMS {
        zw.start_file(format!("OEBPS/c{i}.xhtml"), deflated)
            .unwrap();
        let extra = if i == MAX_SPINE_ITEMS - 1 {
            "<p>Final chapter marker: quicksilverestuary.</p>"
        } else {
            ""
        };
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><h1>Section {i}</h1><p>Short prose paragraph for spine item {i} along the coast.</p>{extra}</body></html>\n"
        );
        zw.write_all(body.as_bytes()).unwrap();
    }

    zw.finish().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    file
}

fn run_full_book_search(
    reader: &mut EpubReader<File>,
    raw_query: &str,
    deadline_dur: Duration,
) -> (usize, bool, Duration, usize, usize) {
    let needle = reading::query(raw_query);
    reader.reset_scan();
    reader.clear_spine_checkpoint();
    let base = reset_peak();
    let start = Instant::now();
    let deadline = start + deadline_dur;

    let mut all_hits: Vec<(usize, reading::Hit)> = Vec::new();
    let mut partial = false;
    let spine_len = reader.package().spine.len();

    for idx in 0..spine_len {
        if Instant::now() >= deadline || reader.decoded_bytes() >= MAX_BOOK_SCAN_BYTES {
            partial = true;
            break;
        }
        let check = || {
            if Instant::now() >= deadline {
                Err(EpubError::LimitExceeded(LimitKind::ReadingTime))
            } else {
                Ok(())
            }
        };
        let chapter = match reader.read_spine_item_checked(idx, &check) {
            Ok(ch) => ch,
            Err(EpubError::LimitExceeded(_)) => {
                partial = true;
                break;
            }
            Err(_) => continue,
        };
        let remaining = MAX_HITS.saturating_sub(all_hits.len());
        if remaining == 0 {
            break;
        }
        let (hits, more) =
            reading::scan(&chapter, &needle, remaining, || Instant::now() < deadline);
        for h in hits {
            all_hits.push((idx, h));
        }
        drop(chapter);
        if more {
            break;
        }
    }

    let elapsed = start.elapsed();
    let retained = current_bytes().saturating_sub(base);
    let peak = peak_bytes().saturating_sub(base);
    let count = all_hits.len();
    drop(all_hits);
    (count, partial, elapsed, retained, peak)
}

// ---------------------------------------------------------------------------
// Standing budget guard tests (fast: < 25s total in debug `cargo test`)
// ---------------------------------------------------------------------------

/// Guard: realistic large novel (400 x 30 KiB) open, parse, 1366x768 layout,
/// and 10-chapter walk with a 2-chapter cache fit well inside the HP Stream budgets.
///
/// Headroom vs HP Stream budgets (16 MiB retained, 16 MiB transient, 5s parse):
/// - open: ~0.19 MiB retained (guard < 2 MiB, >8x headroom), ~0.30 MiB peak
/// - parse ch0: ~0.13 MiB retained (guard < 2 MiB), ~0.25 MiB peak, < 5s
/// - layout ch0 (170 cols & 85 cols -> measure 76): ~4.9 MiB retained (guard < 8 MiB)
/// - 10-chapter walk (2 parsed chapters + 1 layout): ~5.2 MiB retained (guard < 10 MiB,
///   vs 16 MiB budget), ~10.2 MiB peak transient (guard < 14 MiB, vs 16 MiB budget)
#[test]
fn guard_realistic_novel_open_parse_layout_and_walk_fit_budget() {
    let _guard = SERIAL.lock().unwrap();
    assert_eq!(reading_measure(FULL_SCREEN_COLS), 76);
    assert_eq!(reading_measure(SPLIT_SCREEN_COLS), 76);

    let file = build_realistic_novel();

    let base = reset_peak();
    let t = Instant::now();
    let mut reader = EpubReader::open(file).expect("open realistic novel");
    let open_time = t.elapsed();
    let open_ret = current_bytes().saturating_sub(base);
    let open_peak = peak_bytes().saturating_sub(base);
    assert!(open_ret < 2 * MIB, "open retained {}", fmt_mib(open_ret));
    assert!(open_peak < 4 * MIB, "open peak {}", fmt_mib(open_peak));
    assert!(open_time < CHAPTER_PARSE_WALL_BUDGET, "open {open_time:?}");

    let base = reset_peak();
    let t = Instant::now();
    let ch0 = reader.read_spine_item(0).expect("parse ch0");
    let parse_time = t.elapsed();
    let parse_ret = current_bytes().saturating_sub(base);
    let parse_peak = peak_bytes().saturating_sub(base);
    assert!(parse_ret < 2 * MIB, "parse retained {}", fmt_mib(parse_ret));
    assert!(parse_peak < 4 * MIB, "parse peak {}", fmt_mib(parse_peak));
    assert!(
        parse_time < CHAPTER_PARSE_WALL_BUDGET,
        "parse {parse_time:?}"
    );

    let base = reset_peak();
    let lay0 = ChapterLayout::layout_chapter(&ch0, LayoutOptions::for_width(FULL_SCREEN_COLS))
        .expect("layout ch0");
    let lay_ret = current_bytes().saturating_sub(base);
    let lay_peak = peak_bytes().saturating_sub(base);
    assert!(lay_ret < 8 * MIB, "layout retained {}", fmt_mib(lay_ret));
    assert!(lay_peak < 8 * MIB, "layout peak {}", fmt_mib(lay_peak));
    drop(lay0);
    drop(ch0);

    // Move through 10 chapters, retaining current + 1 adjacent parsed chapter + current layout.
    let base = reset_peak();
    let mut prev_ch: Option<ChapterStream> = None;
    let mut cur_ch: Option<ChapterStream> = None;
    let mut cur_layout: Option<ChapterLayout> = None;
    for idx in 0..10 {
        reader.reset_scan();
        let ch = reader.read_spine_item(idx).expect("walk parse");
        let lay = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(FULL_SCREEN_COLS))
            .expect("walk layout");
        prev_ch = cur_ch.take();
        cur_ch = Some(ch);
        cur_layout = Some(lay);
    }
    let walk_ret = current_bytes().saturating_sub(base);
    let walk_peak = peak_bytes().saturating_sub(base);
    assert!(
        open_ret + walk_ret < RETAINED_BUDGET,
        "retained open+walk {}",
        fmt_mib(open_ret + walk_ret)
    );
    assert!(
        walk_peak < TRANSIENT_BUDGET,
        "walk peak {}",
        fmt_mib(walk_peak)
    );
    drop(prev_ch);
    drop(cur_ch);
    drop(cur_layout);
    drop(reader);
}

/// Guard: full-book search on the realistic 400-chapter novel (hit near end + absent word)
/// stays well within the 30s wall-time and 16 MiB transient/retained budgets.
///
/// Headroom: debug wall time ~7.5s each (4x headroom vs 30s), retained < 1 MiB (actual <= 256 B),
/// peak transient ~0.25 MiB (guard < 4 MiB, 64x headroom vs 16 MiB).
#[test]
fn guard_realistic_novel_full_book_search_fits_budget() {
    let _guard = SERIAL.lock().unwrap();
    let file = build_realistic_novel();
    let mut reader = EpubReader::open(file).expect("open novel");

    let (hits, partial, elapsed, retained, peak) =
        run_full_book_search(&mut reader, "quicksilverestuary", FULL_SEARCH_WALL_BUDGET);
    assert_eq!(hits, 1);
    assert!(!partial);
    assert!(
        elapsed < FULL_SEARCH_WALL_BUDGET,
        "search hit took {elapsed:?}"
    );
    assert!(retained < MIB, "search retained {}", fmt_mib(retained));
    assert!(peak < 4 * MIB, "search peak {}", fmt_mib(peak));

    let (hits2, partial2, elapsed2, retained2, peak2) =
        run_full_book_search(&mut reader, "xyzzynonexistentword", FULL_SEARCH_WALL_BUDGET);
    assert_eq!(hits2, 0);
    assert!(!partial2);
    assert!(
        elapsed2 < FULL_SEARCH_WALL_BUDGET,
        "search absent took {elapsed2:?}"
    );
    assert!(retained2 < MIB, "search2 retained {}", fmt_mib(retained2));
    assert!(peak2 < 4 * MIB, "search2 peak {}", fmt_mib(peak2));
}

/// Guard: worst-case at-limits book (2,048 spine items, ~1.84 MiB / ~3.8 MiB normalized ch0,
/// 1,024-cell table, 8,192 links+ids, 1.90 MiB prose ch3, 8 MiB / 8192px image) meets all
/// budgets that currently hold:
/// - open (2,048 spine + TOC): ~1.19 MiB retained (guard < 4 MiB), ~1.75 MiB peak (guard < 6 MiB)
/// - parse ch0 (near 2 MiB XHTML / 4 MiB normalized): ~5.23 MiB retained, ~9.20 MiB peak (< 16 MiB), < 5s
/// - lazy window layout (0..50 blocks) on ch0: ~3.96 MiB retained (< 8 MiB)
/// - ch1 (1,024-cell table): parse + full layout ~3.94 MiB (< 8 MiB)
/// - ch2 (8,192 links+ids): parse ~4.74 MiB (< 8 MiB)
/// - ch3 (1.90 MiB plain prose): parse ~2.89 MiB retained, ~6.73 MiB peak (< 12 MiB), < 5s
/// - 8 MiB / 8,192 px image read: ~8.05 MiB peak (< 16 MiB transient)
/// - full-book search (2,048 spine items, hit + absent): ~2.8s each (< 30s), ~9.20 MiB peak (< 16 MiB)
#[test]
fn guard_limits_book_passing_budgets_hold() {
    let _guard = SERIAL.lock().unwrap();
    let file = build_limits_book();

    let base = reset_peak();
    let t = Instant::now();
    let mut reader = EpubReader::open(file).expect("open limits book");
    let open_time = t.elapsed();
    let open_ret = current_bytes().saturating_sub(base);
    let open_peak = peak_bytes().saturating_sub(base);
    assert_eq!(reader.package().spine.len(), MAX_SPINE_ITEMS);
    assert!(open_ret < 4 * MIB, "open retained {}", fmt_mib(open_ret));
    assert!(open_peak < 6 * MIB, "open peak {}", fmt_mib(open_peak));
    assert!(open_time < CHAPTER_PARSE_WALL_BUDGET, "open {open_time:?}");

    // Parse ch0 (near 2 MiB XHTML & 4 MiB normalized)
    let base = reset_peak();
    let t = Instant::now();
    let ch0 = reader.read_spine_item(0).expect("parse ch0");
    let parse_time = t.elapsed();
    let parse_ret = current_bytes().saturating_sub(base);
    let parse_peak = peak_bytes().saturating_sub(base);
    assert!(parse_time < CHAPTER_PARSE_WALL_BUDGET, "ch0 {parse_time:?}");
    assert!(parse_ret < 8 * MIB, "ch0 retained {}", fmt_mib(parse_ret));
    assert!(
        parse_peak < TRANSIENT_BUDGET,
        "ch0 peak {}",
        fmt_mib(parse_peak)
    );

    // Lazy window layout on ch0 stays well inside the budget.
    let base = reset_peak();
    let mut win_opts = LayoutOptions::for_width(FULL_SCREEN_COLS);
    win_opts.max_memory_bytes = MAX_LAYOUT_MEMORY_BYTES / 2;
    let lay_win = ChapterLayout::layout_block_range(&ch0, 0..50, win_opts).expect("ch0 window");
    let win_ret = current_bytes().saturating_sub(base);
    let win_peak = peak_bytes().saturating_sub(base);
    assert!(
        open_ret + parse_ret + win_ret < RETAINED_BUDGET,
        "open+ch0+window {}",
        fmt_mib(open_ret + parse_ret + win_ret)
    );
    assert!(win_peak < 8 * MIB, "window peak {}", fmt_mib(win_peak));
    drop(lay_win);
    drop(ch0);

    // ch1: 1,024-cell table
    reader.reset_scan();
    let base = reset_peak();
    let ch1 = reader.read_spine_item(1).expect("parse ch1");
    let lay1 = ChapterLayout::layout_chapter(&ch1, LayoutOptions::for_width(FULL_SCREEN_COLS))
        .expect("layout ch1");
    let ch1_ret = current_bytes().saturating_sub(base);
    let ch1_peak = peak_bytes().saturating_sub(base);
    assert!(
        open_ret + ch1_ret < RETAINED_BUDGET,
        "open+ch1+layout {}",
        fmt_mib(open_ret + ch1_ret)
    );
    assert!(ch1_peak < 8 * MIB, "ch1 peak {}", fmt_mib(ch1_peak));
    drop(lay1);
    drop(ch1);

    // ch2: 8,192 links+ids (parse alone fits; open + ch2 + full layout is a documented over)
    reader.reset_scan();
    let base = reset_peak();
    let ch2 = reader.read_spine_item(2).expect("parse ch2");
    let ch2_ret = current_bytes().saturating_sub(base);
    let ch2_peak = peak_bytes().saturating_sub(base);
    assert!(ch2_ret < 8 * MIB, "ch2 parse ret {}", fmt_mib(ch2_ret));
    assert!(ch2_peak < 8 * MIB, "ch2 parse peak {}", fmt_mib(ch2_peak));
    drop(ch2);

    // ch3: ~1.90 MiB plain prose parse
    reader.reset_scan();
    let base = reset_peak();
    let t = Instant::now();
    let ch3 = reader.read_spine_item(3).expect("parse ch3");
    let ch3_time = t.elapsed();
    let ch3_ret = current_bytes().saturating_sub(base);
    let ch3_peak = peak_bytes().saturating_sub(base);
    assert!(ch3_time < CHAPTER_PARSE_WALL_BUDGET, "ch3 {ch3_time:?}");
    assert!(ch3_ret < 6 * MIB, "ch3 parse ret {}", fmt_mib(ch3_ret));
    assert!(ch3_peak < 12 * MIB, "ch3 parse peak {}", fmt_mib(ch3_peak));
    drop(ch3);

    // 8 MiB / 8,192 px image read
    reader.reset_scan();
    let base = reset_peak();
    let t = Instant::now();
    let (img, mime) = reader
        .read_image_checked("OEBPS/big.png", &|| Ok(()))
        .expect("read big.png");
    let img_time = t.elapsed();
    let img_peak = peak_bytes().saturating_sub(base);
    assert_eq!(mime, "image/png");
    assert!(img.len() > 7 * MIB);
    assert!(img_time < CHAPTER_PARSE_WALL_BUDGET, "img {img_time:?}");
    assert!(
        img_peak < TRANSIENT_BUDGET,
        "img peak {}",
        fmt_mib(img_peak)
    );
    drop(img);

    // Full-book search across 2,048 spine items (hit near end + absent word)
    let (hits, partial, stime, sret, speak) =
        run_full_book_search(&mut reader, "quicksilverestuary", FULL_SEARCH_WALL_BUDGET);
    assert_eq!(hits, 1);
    assert!(!partial);
    assert!(stime < FULL_SEARCH_WALL_BUDGET, "search hit {stime:?}");
    assert!(sret < MIB, "search ret {}", fmt_mib(sret));
    assert!(speak < TRANSIENT_BUDGET, "search peak {}", fmt_mib(speak));

    let (hits2, partial2, stime2, sret2, speak2) =
        run_full_book_search(&mut reader, "xyzzynonexistentword", FULL_SEARCH_WALL_BUDGET);
    assert_eq!(hits2, 0);
    assert!(!partial2);
    assert!(stime2 < FULL_SEARCH_WALL_BUDGET, "search absent {stime2:?}");
    assert!(sret2 < MIB, "search2 ret {}", fmt_mib(sret2));
    assert!(
        speak2 < TRANSIENT_BUDGET,
        "search2 peak {}",
        fmt_mib(speak2)
    );
}

// ---------------------------------------------------------------------------
// Full diagnostic report (ignored by default so normal `cargo test` stays fast)
// Run with:
//   cargo test -p grimoire-core --test epub_budget -- --ignored --nocapture --test-threads=1
// ---------------------------------------------------------------------------

fn find_layout_prose_threshold(cap_bytes: usize) -> (usize, usize, usize) {
    // Binary search paragraph count (~245 B prose each) that still fits `layout_chapter`.
    let para = "<p>The tide moved slowly along the shingle bank while the lantern hung steady above the timber jetty, casting a pale amber strip across the dark water as gulls wheeled in the cold mist and the ferry bell rang twice from the far headland.</p>\n";
    let mut lo = 1usize;
    let mut hi = 1_200usize;
    let mut best = (0usize, 0usize, 0usize);
    let mut opts = LayoutOptions::for_width(FULL_SCREEN_COLS);
    opts.max_memory_bytes = cap_bytes;

    while lo <= hi {
        let mid = (lo + hi) / 2;
        let mut xhtml = String::with_capacity(mid * para.len() + 128);
        xhtml.push_str("<html xmlns=\"http://www.w3.org/1999/xhtml\"><body>");
        for _ in 0..mid {
            xhtml.push_str(para);
        }
        xhtml.push_str("</body></html>");
        let ch = parse_xhtml_chapter("t.xhtml", &xhtml, false, &Default::default()).unwrap();
        let base = reset_peak();
        match ChapterLayout::layout_chapter(&ch, opts) {
            Ok(lay) => {
                let actual = current_bytes().saturating_sub(base);
                best = (xhtml.len(), lay.estimated_bytes, actual);
                lo = mid + 1;
            }
            Err(_) => {
                hi = mid - 1;
            }
        }
    }
    best
}

fn print_book_diagnostics(label: &str, file: File) {
    println!("\n--- Book: {label} ---");
    let base0 = reset_peak();
    let t0 = Instant::now();
    let mut reader = EpubReader::open(file).expect("open epub");
    let open_time = t0.elapsed();
    let open_retained = current_bytes().saturating_sub(base0);
    let open_peak = peak_bytes().saturating_sub(base0);
    println!(
        "  open: time={open_time:?}, retained={}, peak={}, VmHWM={:?} KiB",
        fmt_mib(open_retained),
        fmt_mib(open_peak),
        vm_hwm_kib()
    );

    let base1 = reset_peak();
    let t1 = Instant::now();
    let ch0 = reader.read_spine_item(0).expect("parse ch0");
    let parse_time = t1.elapsed();
    let parse_retained = current_bytes().saturating_sub(base1);
    let parse_peak = peak_bytes().saturating_sub(base1);
    println!(
        "  parse ch0 (blocks={}): time={parse_time:?}, retained={}, peak={}, VmHWM={:?} KiB",
        ch0.blocks.len(),
        fmt_mib(parse_retained),
        fmt_mib(parse_peak),
        vm_hwm_kib()
    );

    let base2 = reset_peak();
    let t2 = Instant::now();
    let lay_res = ChapterLayout::layout_chapter(&ch0, LayoutOptions::for_width(FULL_SCREEN_COLS));
    let lay_time = t2.elapsed();
    let lay_retained = current_bytes().saturating_sub(base2);
    let lay_peak = peak_bytes().saturating_sub(base2);
    match &lay_res {
        Ok(lay) => {
            let total_cells: usize = lay.lines.iter().map(|l| l.cells.len()).sum();
            let total_cell_cap: usize = lay.lines.iter().map(|l| l.cells.capacity()).sum();
            println!(
                "  layout ch0 (16 MiB cap, lines={}, cells={total_cells}, cell_cap={total_cell_cap}, est={}): time={lay_time:?}, retained={}, peak={}, VmHWM={:?} KiB",
                lay.lines.len(),
                fmt_mib(lay.estimated_bytes),
                fmt_mib(lay_retained),
                fmt_mib(lay_peak),
                vm_hwm_kib()
            );
        }
        Err(e) => println!(
            "  layout ch0 (16 MiB cap): ERR({e}), time={lay_time:?}, peak={}, VmHWM={:?} KiB",
            fmt_mib(lay_peak),
            vm_hwm_kib()
        ),
    }
    drop(lay_res);

    let mut worker_opts = LayoutOptions::for_width(FULL_SCREEN_COLS);
    worker_opts.max_memory_bytes = MAX_LAYOUT_MEMORY_BYTES / 2;
    let base2b = reset_peak();
    let t2b = Instant::now();
    let lay_worker = ChapterLayout::layout_chapter(&ch0, worker_opts);
    let lay_w_time = t2b.elapsed();
    let lay_w_retained = current_bytes().saturating_sub(base2b);
    let lay_w_peak = peak_bytes().saturating_sub(base2b);
    match &lay_worker {
        Ok(lay) => println!(
            "  layout ch0 (8 MiB worker cap, lines={}, est={}): time={lay_w_time:?}, retained={}, peak={}",
            lay.lines.len(),
            fmt_mib(lay.estimated_bytes),
            fmt_mib(lay_w_retained),
            fmt_mib(lay_w_peak),
        ),
        Err(e) => println!(
            "  layout ch0 (8 MiB worker cap): ERR({e}), time={lay_w_time:?}, peak={}",
            fmt_mib(lay_w_peak),
        ),
    }
    drop(lay_worker);

    let base2c = reset_peak();
    let t2c = Instant::now();
    let lay_win = ChapterLayout::layout_block_range(&ch0, 0..50.min(ch0.blocks.len()), worker_opts);
    let lay_win_time = t2c.elapsed();
    let lay_win_retained = current_bytes().saturating_sub(base2c);
    let lay_win_peak = peak_bytes().saturating_sub(base2c);
    if let Ok(lay) = &lay_win {
        println!(
            "  layout ch0 window (0..50 blocks, lines={}, est={}): time={lay_win_time:?}, retained={}, peak={}",
            lay.lines.len(),
            fmt_mib(lay.estimated_bytes),
            fmt_mib(lay_win_retained),
            fmt_mib(lay_win_peak),
        );
    }
    drop(lay_win);
    drop(ch0);

    let base3 = reset_peak();
    let t3 = Instant::now();
    let mut prev_ch: Option<ChapterStream> = None;
    let mut cur_ch: Option<ChapterStream> = None;
    let mut cur_layout: Option<ChapterLayout> = None;
    let mut walk_layout_errs = 0usize;
    for idx in 0..10 {
        reader.reset_scan();
        let ch = reader.read_spine_item(idx).expect("walk parse");
        let lay = ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(FULL_SCREEN_COLS));
        prev_ch = cur_ch.take();
        cur_ch = Some(ch);
        match lay {
            Ok(l) => cur_layout = Some(l),
            Err(_) => {
                walk_layout_errs += 1;
                cur_layout = None;
            }
        }
    }
    let walk_time = t3.elapsed();
    let walk_retained = current_bytes().saturating_sub(base3);
    let walk_peak = peak_bytes().saturating_sub(base3);
    println!(
        "  walk 10 chapters (2-ch cache + layout, errs={walk_layout_errs}): time={walk_time:?}, retained={}, peak={}, VmHWM={:?} KiB",
        fmt_mib(walk_retained),
        fmt_mib(walk_peak),
        vm_hwm_kib()
    );
    drop(prev_ch);
    drop(cur_ch);
    drop(cur_layout);

    let (hits, partial, stime, sret, speak) =
        run_full_book_search(&mut reader, "quicksilverestuary", FULL_SEARCH_WALL_BUDGET);
    println!(
        "  search (hit near end): hits={hits}, partial={partial}, time={stime:?}, retained={}, peak={}, VmHWM={:?} KiB",
        fmt_mib(sret),
        fmt_mib(speak),
        vm_hwm_kib()
    );

    let (hits2, partial2, stime2, sret2, speak2) =
        run_full_book_search(&mut reader, "xyzzynonexistentword", FULL_SEARCH_WALL_BUDGET);
    println!(
        "  search (absent): hits={hits2}, partial={partial2}, time={stime2:?}, retained={}, peak={}, VmHWM={:?} KiB",
        fmt_mib(sret2),
        fmt_mib(speak2),
        vm_hwm_kib()
    );

    if reader.package().spine.len() == MAX_SPINE_ITEMS {
        for (idx, desc) in [
            (1usize, "ch1 (1024-cell table)"),
            (2, "ch2 (8192 links+ids)"),
            (3, "ch3 (2 MiB plain prose)"),
        ] {
            reader.reset_scan();
            let b = reset_peak();
            let t = Instant::now();
            let ch = reader.read_spine_item(idx).expect(desc);
            let pt = t.elapsed();
            let pr = current_bytes().saturating_sub(b);
            let pp = peak_bytes().saturating_sub(b);

            let bl = reset_peak();
            let tl = Instant::now();
            let lay =
                ChapterLayout::layout_chapter(&ch, LayoutOptions::for_width(FULL_SCREEN_COLS));
            let lt = tl.elapsed();
            let lr = current_bytes().saturating_sub(bl);
            let lp = peak_bytes().saturating_sub(bl);
            println!(
                "  {desc}: parse={pt:?} ret={} peak={} | layout={lt:?} res={} ret={} peak={}",
                fmt_mib(pr),
                fmt_mib(pp),
                match &lay {
                    Ok(l) => format!(
                        "Ok(lines={}, est={})",
                        l.lines.len(),
                        fmt_mib(l.estimated_bytes)
                    ),
                    Err(e) => format!("Err({e})"),
                },
                fmt_mib(lr),
                fmt_mib(lp),
            );
            drop(lay);
            drop(ch);
        }

        reader.reset_scan();
        let bi = reset_peak();
        let ti = Instant::now();
        let (img_bytes, mime) = reader
            .read_image_checked("OEBPS/big.png", &|| Ok(()))
            .expect("read big.png");
        let it = ti.elapsed();
        let ir = current_bytes().saturating_sub(bi);
        let ip = peak_bytes().saturating_sub(bi);
        println!(
            "  read_image_checked(big.png, {mime}, {} B): time={it:?}, retained={}, peak={}",
            img_bytes.len(),
            fmt_mib(ir),
            fmt_mib(ip)
        );
        drop(img_bytes);
    }

    drop(reader);
}

#[test]
#[ignore = "full diagnostic report; run with: cargo test -p grimoire-core --test epub_budget -- --ignored --nocapture --test-threads=1"]
fn diagnostic_full_budget_table_and_layout_threshold() {
    let _guard = SERIAL.lock().unwrap();
    println!("\n=== EPUB HP Stream Budget Full Diagnostic ===");
    println!(
        "Struct sizes: DisplayLine={} B, DisplaySpan={} B, CellMapping={} B, LogicalPosition={} B, NodeAnchor={} B",
        size_of::<DisplayLine>(),
        size_of::<DisplaySpan>(),
        size_of::<CellMapping>(),
        size_of::<LogicalPosition>(),
        size_of::<NodeAnchor>(),
    );
    println!("Initial VmHWM: {:?} KiB", vm_hwm_kib());

    print_book_diagnostics("realistic_novel (400 x 30.6 KiB)", build_realistic_novel());
    print_book_diagnostics(
        "limits_book (2048 spine, 1.84 MiB/3.8 MiB ch0, 1024 table, 8192 links, 1.90 MiB ch3, 8 MiB img)",
        build_limits_book(),
    );

    let (x8, est8, act8) = find_layout_prose_threshold(MAX_LAYOUT_MEMORY_BYTES / 2);
    let (x16, est16, act16) = find_layout_prose_threshold(MAX_LAYOUT_MEMORY_BYTES);
    println!(
        "\nLayout prose ceiling:\n  8 MiB worker cap: max XHTML = {} B ({:.1} KiB), est = {}, actual heap = {}\n  16 MiB default cap: max XHTML = {} B ({:.1} KiB), est = {}, actual heap = {}",
        x8,
        x8 as f64 / 1024.0,
        fmt_mib(est8),
        fmt_mib(act8),
        x16,
        x16 as f64 / 1024.0,
        fmt_mib(est16),
        fmt_mib(act16),
    );
}
