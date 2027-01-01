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
//! Run the full diagnostic measurement table (including VmHWM):
//!   `cargo test -p grimoire-core --test epub_budget -- --ignored --nocapture --test-threads=1`

#![cfg(test)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::mem::size_of;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use grimoire_core::epub::layout::{ChapterRows, LayoutOptions, READER_LAYOUT_BYTES};
use grimoire_core::epub::limits::{
    MAX_BOOK_SCAN_BYTES, MAX_IMAGE_BYTES, MAX_LAYOUT_MEMORY_BYTES, MAX_LINKS_AND_IDS,
    MAX_SPINE_ITEMS, MAX_TABLE_CELLS,
};
use grimoire_core::epub::reading::{self, MAX_HITS};
use grimoire_core::epub::{
    CellMapping, ChapterLayout, DisplayLine, DisplaySpan, EpubError, EpubReader, LimitKind,
    LogicalPosition, NodeAnchor, parse_xhtml_chapter, reading_measure,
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

/// How long this thread has worked so far. The budgets are about the reader's own speed, so what
/// the machine does for other programs meanwhile doesn't count.
#[cfg(unix)]
fn worked() -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &raw mut time) };
    assert_eq!(read, 0);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[cfg(not(unix))]
fn worked() -> Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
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
const SCREEN_ROWS: usize = 43;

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

/// Build a raw-extraction fixture with an 8192x8192 IHDR and padding near 8 MiB.
/// The IDAT is only a stub, so this fixture is never passed to an image decoder.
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
    let start = worked();
    let deadline = start + deadline_dur;

    let mut all_hits: Vec<(usize, reading::Hit)> = Vec::new();
    let mut partial = false;
    let spine_len = reader.package().spine.len();

    for idx in 0..spine_len {
        if worked() >= deadline || reader.decoded_bytes() >= MAX_BOOK_SCAN_BYTES {
            partial = true;
            break;
        }
        let section_end = deadline.min(worked() + CHAPTER_PARSE_WALL_BUDGET);
        let check = || {
            if worked() >= section_end {
                Err(EpubError::LimitExceeded(LimitKind::ReadingTime))
            } else {
                Ok(())
            }
        };
        let chapter = match reader.resume_spine_item(idx, &check) {
            Ok(ch) => ch,
            Err(EpubError::LimitExceeded(LimitKind::ReadingTime)) => {
                partial = true;
                continue;
            }
            Err(EpubError::LimitExceeded(_)) => {
                partial = true;
                break;
            }
            Err(error) => panic!("search section {idx}: {error}"),
        };
        let remaining = MAX_HITS.saturating_sub(all_hits.len());
        let (hits, end) = reading::scan(&chapter, &needle, remaining, || check().is_ok());
        for h in hits {
            all_hits.push((idx, h));
        }
        drop(chapter);
        reader.clear_spine_checkpoint();
        partial |= end == reading::ScanEnd::Interrupted;
        if end == reading::ScanEnd::MoreMatches {
            break;
        }
    }

    let elapsed = worked() - start;
    let retained = current_bytes().saturating_sub(base);
    let peak = peak_bytes().saturating_sub(base);
    let count = all_hits.len();
    drop(all_hits);
    (count, partial, elapsed, retained, peak)
}

#[derive(Debug)]
struct Measurement {
    elapsed: Duration,
    retained: usize,
    peak: usize,
}

fn measure<T>(operation: impl FnOnce() -> T) -> (T, Measurement) {
    let base = reset_peak();
    let start = worked();
    let result = operation();
    let sample = Measurement {
        elapsed: worked() - start,
        retained: current_bytes().saturating_sub(base),
        peak: peak_bytes().saturating_sub(base),
    };
    (result, sample)
}

impl Measurement {
    fn print(&self, label: &str) {
        println!(
            "  {label}: time={:?}, retained={}, peak={}, VmHWM={:?} KiB",
            self.elapsed,
            fmt_mib(self.retained),
            fmt_mib(self.peak),
            vm_hwm_kib()
        );
    }

    fn within_budget(&self, retained_before: usize) {
        assert!(
            retained_before + self.retained <= RETAINED_BUDGET,
            "{self:?}"
        );
        assert!(self.peak <= TRANSIENT_BUDGET, "{self:?}");
    }
}

fn render(
    rows: &ChapterRows,
    chapter: &grimoire_core::epub::ChapterStream,
    top: usize,
    check: &dyn Fn() -> Result<(), EpubError>,
) -> ChapterLayout {
    let layout = rows
        .window(chapter, top, SCREEN_ROWS, check)
        .expect("reader window");
    assert!(layout.estimated_bytes <= READER_LAYOUT_BYTES);
    assert!(layout.row_range.contains(&top));
    assert!(!layout.lines.is_empty());
    layout
}

fn open_chapter(reader: &mut EpubReader<File>, index: usize, open_retained: usize) {
    reader.reset_scan();
    let started = worked();
    let check = || {
        if worked() - started < CHAPTER_PARSE_WALL_BUDGET {
            Ok(())
        } else {
            Err(EpubError::LimitExceeded(LimitKind::ReadingTime))
        }
    };
    let (chapter, parsed) = measure(|| {
        reader
            .read_spine_item_checked(index, &check)
            .expect("parse")
    });
    parsed.print(&format!("ch{index} parse"));
    parsed.within_budget(open_retained);

    let (rows, index_sample) =
        measure(|| ChapterRows::new(&chapter, FULL_SCREEN_COLS, &check).expect("index"));
    let resident = open_retained + parsed.retained + index_sample.retained;
    let (layout, first) = measure(|| render(&rows, &chapter, 0, &check));
    index_sample.print(&format!("ch{index} row index"));
    first.print(&format!("ch{index} first window (8 MiB cap)"));
    index_sample.within_budget(open_retained + parsed.retained);
    assert!(
        index_sample.retained + first.peak <= TRANSIENT_BUDGET,
        "{index_sample:?} {first:?}"
    );
    first.within_budget(resident);
    check().expect("parse and open within the worker deadline");
    drop(layout);

    let (last, end) = measure(|| {
        render(
            &rows,
            &chapter,
            rows.len().saturating_sub(SCREEN_ROWS),
            &|| Ok(()),
        )
    });
    end.print(&format!("ch{index} end window (8 MiB cap)"));
    assert_eq!(last.row_range.end, rows.len());
    end.within_budget(resident);

    // The worker releases the current window before a width change.
    drop(last);
    let (narrow, reindex) =
        measure(|| ChapterRows::new(&chapter, 38, &|| Ok(())).expect("narrow index"));
    reindex.print(&format!("ch{index} overlapping indexes (8 MiB cap)"));
    reindex.within_budget(resident);
    assert!(index_sample.retained + reindex.peak <= TRANSIENT_BUDGET);
    drop(rows);
    let (_, resized) = measure(|| {
        render(
            &narrow,
            &chapter,
            narrow.len().saturating_sub(SCREEN_ROWS),
            &|| Ok(()),
        )
    });
    resized.print(&format!("ch{index} narrow index + end window (8 MiB cap)"));
    resized.within_budget(open_retained + parsed.retained + reindex.retained);
    assert!(reindex.retained + resized.peak <= TRANSIENT_BUDGET);
}

fn walk(reader: &mut EpubReader<File>) -> Measurement {
    let (_, sample) = measure(|| {
        let mut current = None;
        for index in 0..10 {
            drop(current.take());
            reader.reset_scan();
            let chapter = reader.read_spine_item(index).expect("walk parse");
            let rows =
                ChapterRows::new(&chapter, FULL_SCREEN_COLS, &|| Ok(())).expect("walk index");
            let layout = render(&rows, &chapter, 0, &|| Ok(()));
            current = Some((chapter, rows, layout));
        }
        current
    });
    sample
}

fn check_search(reader: &mut EpubReader<File>, peak_budget: usize, retained_room: usize) {
    for (query, expected) in [("quicksilverestuary", 1), ("xyzzynonexistentword", 0)] {
        let (hits, partial, elapsed, retained, peak) =
            run_full_book_search(reader, query, FULL_SEARCH_WALL_BUDGET);
        let sample = Measurement {
            elapsed,
            retained,
            peak,
        };
        sample.print(&format!("search for {query}"));
        assert!(!partial, "partial search for {query}: {sample:?}");
        assert_eq!(hits, expected);
        assert!(elapsed < FULL_SEARCH_WALL_BUDGET, "{sample:?}");
        assert!(peak <= peak_budget, "{sample:?}");
        assert!(retained < MIB && retained <= retained_room, "{sample:?}");
    }
}

fn check_novel_layout() {
    assert_eq!(reading_measure(FULL_SCREEN_COLS), 76);
    assert_eq!(reading_measure(SPLIT_SCREEN_COLS), 76);
    let file = build_realistic_novel();
    let (mut reader, open) = measure(|| EpubReader::open(file).expect("open novel"));
    open.print("open");
    assert!(open.retained < 2 * MIB && open.peak < 4 * MIB, "{open:?}");
    open_chapter(&mut reader, 0, open.retained);
    let sample = walk(&mut reader);
    sample.print("10-chapter walk");
    sample.within_budget(open.retained);
}

fn check_limits_book() {
    let file = build_limits_book();
    let (mut reader, open) = measure(|| EpubReader::open(file).expect("open limits book"));
    open.print("open");
    assert_eq!(reader.package().spine.len(), MAX_SPINE_ITEMS);
    assert!(open.retained < 4 * MIB && open.peak < 6 * MIB, "{open:?}");
    for index in 0..4 {
        open_chapter(&mut reader, index, open.retained);
    }
    let sample = walk(&mut reader);
    sample.print("10-chapter walk");
    sample.within_budget(open.retained);

    reader.reset_scan();
    let ((image, mime), sample) = measure(|| {
        reader
            .read_image_checked("OEBPS/big.png", &|| Ok(()))
            .expect("image")
    });
    assert_eq!(mime, "image/png");
    assert!(image.len() > 7 * MIB);
    sample.print("image (8 MiB)");
    sample.within_budget(open.retained);
    drop(image);
    reader.reset_scan();
    let (current, resident) = measure(|| {
        let chapter = reader
            .read_spine_item(0)
            .expect("current chapter for search");
        let rows = ChapterRows::new(&chapter, FULL_SCREEN_COLS, &|| Ok(())).unwrap();
        let layout = render(&rows, &chapter, 0, &|| Ok(()));
        (chapter, rows, layout)
    });
    resident.within_budget(open.retained);
    check_search(
        &mut reader,
        TRANSIENT_BUDGET,
        RETAINED_BUDGET - open.retained - resident.retained,
    );
    drop(current);
}

#[test]
fn guard_realistic_novel_open_parse_layout_and_walk_fit_budget() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    check_novel_layout();
}

#[test]
fn guard_realistic_novel_full_book_search_fits_budget() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut reader = EpubReader::open(build_realistic_novel()).expect("open novel");
    check_search(&mut reader, 4 * MIB, MIB);
}

#[test]
fn guard_limits_book_opens_and_walks_within_budget() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    check_limits_book();
}

#[test]
fn a_single_near_limit_paragraph_can_open_scroll_and_jump() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let count = 2 * MIB - 1024;
    let text = format!(
        "<html><body><p>{}end marker</p></body></html>",
        "a".repeat(count)
    );
    let chapter = parse_xhtml_chapter("one.xhtml", &text, false, &Default::default()).unwrap();
    drop(text);
    let (_, sample) = measure(|| {
        let check = || Ok(());
        let rows = ChapterRows::new(&chapter, FULL_SCREEN_COLS, &check).unwrap();
        let first = render(&rows, &chapter, 0, &check);
        drop(first);
        let pos = LogicalPosition {
            block_index: 0,
            anchor: chapter.blocks[0].anchor.clone(),
            byte_offset: count,
        };
        let row = rows
            .row_for_position(&chapter, &pos, &check)
            .unwrap()
            .unwrap();
        let last = render(&rows, &chapter, row, &check);
        assert!(last.cell_for_position(&pos).is_some());
        assert_eq!(last.row_range.end, rows.len());
        assert!(
            last.lines
                .last()
                .unwrap()
                .plain_text()
                .ends_with("end marker")
        );
        (rows, last)
    });
    sample.within_budget(count);
    assert!(sample.elapsed < CHAPTER_PARSE_WALL_BUDGET, "{sample:?}");
}

#[test]
fn a_long_mixed_direction_paragraph_keeps_bidi_scratch_bounded() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let prose = "a\u{05d0}".repeat(600_000);
    let text = format!("<html><body><p dir='rtl'>{prose}</p></body></html>");
    drop(prose);
    let chapter = parse_xhtml_chapter("rtl.xhtml", &text, false, &Default::default()).unwrap();
    let bytes = text.len();
    drop(text);
    let (rows, index) =
        measure(|| ChapterRows::new(&chapter, FULL_SCREEN_COLS, &|| Ok(())).unwrap());
    let (window, sample) = measure(|| render(&rows, &chapter, rows.len() / 2, &|| Ok(())));
    index.within_budget(bytes);
    sample.within_budget(bytes + index.retained);
    assert!(
        index.retained + sample.peak <= TRANSIENT_BUDGET,
        "{index:?} {sample:?}"
    );
    assert!(
        index.elapsed + sample.elapsed < CHAPTER_PARSE_WALL_BUDGET,
        "{index:?} {sample:?}"
    );
    assert!(window.row_range.end < rows.len());
    assert!(window.lines.iter().all(|line| line.rtl));
    assert!(window.lines[0].plain_text().contains('\u{05d0}'));
    drop(window);
    for top in [rows.len() / 4, rows.len() / 2 + 1, 3 * rows.len() / 4] {
        let (window, refresh) = measure(|| render(&rows, &chapter, top, &|| Ok(())));
        refresh.print(&format!("mixed-direction refresh at row {top}"));
        assert!(window.row_range.contains(&top));
        refresh.within_budget(bytes + index.retained);
    }
}

fn print_full_layout_prose_threshold(cap_bytes: usize) {
    const MAX_PARAGRAPHS: usize = 1_200;
    let para = "<p>The tide moved slowly along the shingle bank while the lantern hung steady above the timber jetty, casting a pale amber strip across the dark water as gulls wheeled in the cold mist and the ferry bell rang twice from the far headland.</p>\n";
    let mut options = LayoutOptions::for_width(FULL_SCREEN_COLS);
    options.max_memory_bytes = cap_bytes;

    let mut lo = 1;
    let mut hi = MAX_PARAGRAPHS;
    let mut best = None;
    let mut rejected = None;
    while lo <= hi {
        let paragraphs = (lo + hi) / 2;
        let xhtml = format!("<html><body>{}</body></html>", para.repeat(paragraphs));
        let chapter = parse_xhtml_chapter("probe.xhtml", &xhtml, false, &Default::default())
            .expect("parse layout probe");
        let (result, sample) = measure(|| ChapterLayout::layout_chapter(&chapter, options));
        match result {
            Ok(layout) => {
                best = Some((xhtml.len(), layout.estimated_bytes, sample.retained));
                lo = paragraphs + 1;
            }
            Err(EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes)) => {
                rejected = Some(xhtml.len());
                hi = paragraphs - 1;
            }
            Err(error) => panic!("full layout probe at {} bytes: {error}", xhtml.len()),
        }
    }
    let (bytes, estimated, retained) = best.expect("one paragraph should fit");
    let cap = fmt_mib(cap_bytes);
    let footprint = format!(
        "estimated {}, retained {}",
        fmt_mib(estimated),
        fmt_mib(retained)
    );
    match rejected {
        Some(next) => println!(
            "  {cap} cap: fixture ceiling {bytes} B XHTML ({footprint}), {next} B hit the layout cap"
        ),
        None => println!("  {cap} cap: at least {bytes} B XHTML ({footprint})"),
    }
}

#[test]
#[ignore = "full diagnostic report"]
fn diagnostic_full_budget_table() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    println!(
        "Struct sizes: DisplayLine={} B, DisplaySpan={} B, CellMapping={} B, LogicalPosition={} B, NodeAnchor={} B",
        size_of::<DisplayLine>(),
        size_of::<DisplaySpan>(),
        size_of::<CellMapping>(),
        size_of::<LogicalPosition>(),
        size_of::<NodeAnchor>()
    );
    println!("Realistic novel");
    check_novel_layout();
    let mut book = EpubReader::open(build_realistic_novel()).unwrap();
    check_search(&mut book, 4 * MIB, MIB);
    drop(book);
    println!("Limits book");
    check_limits_book();
    println!("Whole-chapter layout probes for comparison (the reader uses windows)");
    print_full_layout_prose_threshold(READER_LAYOUT_BYTES);
    print_full_layout_prose_threshold(MAX_LAYOUT_MEMORY_BYTES);
}
