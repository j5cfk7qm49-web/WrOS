#![cfg(target_os = "linux")]

#[path = "../src/pdf_reader/mod.rs"]
mod pdf_reader;
#[path = "../src/worker_pipe.rs"]
mod worker_pipe;

use pdf_reader::{Error, Failure, MAX_FILE_BYTES, Reply, Request, Session, Tile};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

// One lock for every test that takes the PDF helper permit, shared with the
// module's own tests (cr258_arch_3) so they never hold the permit at once.
use pdf_reader::PDF_TEST_LOCK as TEST_WORKER;
// Long enough for the stand-in to start on a busy machine, far shorter than it hangs.
const SHORT: Duration = Duration::from_secs(3);
const NORMAL: Duration = Duration::from_secs(60);

const FIXTURE: &str = r#"
import pathlib, socket, struct, sys, time

mode = sys.argv[1]
sock = socket.socket(fileno=1)
pipe = sock.makefile("rb")

def reply(op, payload):
    sock.sendall(struct.pack("<4I", 2, op, 0, len(payload)) + payload)

pipe.read(8)
if mode == "open-hang":
    time.sleep(300)
reply(0, struct.pack("<I", 1))

while request := pipe.read(36):
    version, op, page, *tile = struct.unpack("<9I", request)
    if mode == "hang":
        if len(sys.argv) > 2:
            pathlib.Path(sys.argv[2]).touch()
        time.sleep(300)
    if mode == "exit":
        sock.sendall(b"\x01\x00")
        sys.exit(17)
    if mode == "version":
        sock.sendall(struct.pack("<4I", 1, op, 0, 0))
    elif mode == "oversize":
        sock.sendall(struct.pack("<4I", 2, op, 0, 0xffffffff))
    elif mode == "geometry":
        reply(op, struct.pack("<6f2I", 0, 0, float("nan"), 100, 200, 100, 0, 0))
    elif mode == "page-content":
        reply(op, struct.pack("<6f2I", 0, 0, 200, 100, 100, 200, 1, 4))
    elif mode == "offset":
        glyph = struct.pack("<3I4f", 7, ord("A"), 2, 10, 20, 15, 30)
        reply(op, glyph + glyph)
    elif op == 1:
        reply(op, struct.pack("<6f2I", 0, 0, 200, 100, 100, 200, 1, 3) + b"iv")
    elif op == 2:
        glyph = struct.pack("<3I4f", 7, 2, 2, 10, 20, 15, 30)
        reply(op, glyph + struct.pack("<7I", 8, 10, 1, 0, 0, 0, 0))
    elif mode == "long-field":
        reply(op, b'{"info":{"title":"' + b'x'*4097 + b'"}}')
    elif mode == "long-list":
        reply(op, b'{"xmp":{"creators":[' + b'"x",'*64 + b'"x"]}}')
    elif mode == "bad-metadata":
        reply(op, b'{"info":{"title":"bad\u0007ctrl"},"xmp":{},"image_only":false}')
    elif op == 3:
        reply(op, bytes([0x14, 0x64, 0xe0, 0xff]) * tile[-2] * tile[-1])
    elif op == 4:
        reply(op, b'{"info":{"title":"Info Title","author":"Ada Lovelace","creation_date":"D:20240501120000Z"},"xmp":{"title":"XMP Title","creators":["Ada Lovelace"],"doi":"10.1000/xyz"},"image_only":false}')
"#;

fn python() -> PathBuf {
    if let Some(path) = std::env::var_os("WROS_TOOLS_PYTHON")
        .or_else(|| option_env!("WROS_TOOLS_PYTHON").map(Into::into))
    {
        return PathBuf::from(path);
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join("python3"))
        .find(|path| path.is_file())
        .expect("Python from the WrOS test environment")
}

fn input() -> File {
    File::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap()
}

fn fixture(mode: &str, timeout: Duration) -> Result<Session, Error> {
    fixture_with_marker(mode, timeout, None)
}

fn fixture_with_marker(
    mode: &str,
    timeout: Duration,
    marker: Option<&Path>,
) -> Result<Session, Error> {
    let mut command = Command::new(python());
    command.args(["-I", "-c", FIXTURE, mode]);
    command.args(marker);
    Session::open_with(&input(), &mut command, timeout, || false)
}

fn healthy() {
    let mut session = fixture("ok", NORMAL).unwrap();
    assert_eq!(session.page_count(), 1);
    assert!(matches!(
        session.request(Request::Page(0), || false),
        Ok(Reply::Page(_))
    ));
}

#[test]
fn accepts_page_facts_source_offsets_and_bgra() {
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let mut session = fixture("ok", NORMAL).unwrap();
    assert_eq!(session.page_count(), 1);
    assert!(matches!(fixture("ok", NORMAL), Err(Error::Busy)));
    let Reply::Page(facts) = session.request(Request::Page(0), || false).unwrap() else {
        panic!("missing page facts");
    };
    assert_eq!(
        (facts.width, facts.height, facts.rotation),
        (100.0, 200.0, 1)
    );
    assert_eq!(facts.crop.right, 200.0);
    assert_eq!(facts.label.as_deref(), Some("iv"));
    assert!(facts.images && facts.other_content);
    let Reply::Text(chars) = session.request(Request::Text(0), || false).unwrap() else {
        panic!("missing text");
    };
    assert_eq!((chars[0].offset, chars[0].value), (7, '\u{2}'));
    assert_eq!(chars[0].bounds.unwrap().left, 10.0);
    assert!(!chars[0].generated);
    assert_eq!((chars[1].offset, chars[1].value), (8, '\n'));
    assert!(chars[1].generated && chars[1].bounds.is_none());

    let mut tile = Tile {
        page_width: 100,
        page_height: 200,
        x: 2,
        y: 3,
        width: 1,
        height: 1,
    };
    let Reply::Tile(pixels) = session.request(Request::Tile(0, tile), || false).unwrap() else {
        panic!("missing tile");
    };
    assert_eq!(pixels, [0x14, 0x64, 0xe0, 0xff]);
    tile.x = u32::MAX;
    assert!(matches!(
        session.request(Request::Tile(0, tile), || false),
        Err(Error::Pdf(Failure::Limit))
    ));
    assert!(matches!(
        session.request(Request::Page(1), || false),
        Err(Error::Pdf(Failure::InvalidPage))
    ));
    assert!(session.request(Request::Page(0), || false).is_ok());
}

#[test]
fn rejects_oversized_and_writable_descriptors_before_spawn() {
    let file = tempfile::NamedTempFile::new().unwrap();
    file.as_file().set_len(MAX_FILE_BYTES + 1).unwrap();
    assert!(matches!(
        Session::open(file.as_file(), || false),
        Err(Error::Pdf(Failure::InvalidFile))
    ));
    let read_only = File::open(file.path()).unwrap();
    assert!(matches!(
        Session::open(&read_only, || false),
        Err(Error::Pdf(Failure::Limit))
    ));
}

#[test]
fn bad_lengths_versions_geometry_and_offsets_retire_the_session() {
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    for (mode, request) in [
        ("oversize", Request::Text(0)),
        ("version", Request::Page(0)),
        ("geometry", Request::Page(0)),
        ("page-content", Request::Page(0)),
        ("offset", Request::Text(0)),
    ] {
        let mut session = fixture(mode, NORMAL).unwrap();
        assert!(
            matches!(session.request(request, || false), Err(Error::InvalidReply)),
            "{mode}"
        );
        assert!(matches!(
            session.request(Request::Page(0), || false),
            Err(Error::Exited)
        ));
        healthy();
    }
}

#[test]
fn stalled_open_and_stalled_page_have_deadlines() {
    // Allow time for scheduling and reaping the worker on a busy builder.
    const SCHEDULING: Duration = Duration::from_secs(10);
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let start = Instant::now();
    assert!(matches!(fixture("open-hang", SHORT), Err(Error::TimedOut)));
    assert!(start.elapsed() < SHORT + SCHEDULING);
    let mut session = fixture("hang", SHORT).unwrap();
    let start = Instant::now();
    assert!(matches!(
        session.request(Request::Page(0), || false),
        Err(Error::TimedOut)
    ));
    assert!(start.elapsed() < SHORT + SCHEDULING);
    healthy();
}

#[test]
fn cancelling_an_in_flight_request_allows_an_explicit_reopen() {
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let reading = dir.path().join("reading");
    let mut session = fixture_with_marker("hang", NORMAL, Some(&reading)).unwrap();
    assert!(matches!(
        session.request(Request::Text(0), || reading.exists()),
        Err(Error::Cancelled)
    ));
    healthy();
}

#[test]
fn foreground_open_preempts_an_in_flight_background_page_request() {
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let reading = dir.path().join("reading");
    let mut background = fixture_with_marker("hang", NORMAL, Some(&reading)).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    background.mark_background(Arc::clone(&cancel));

    std::thread::scope(|scope| {
        let scan = scope.spawn(|| {
            background.request(Request::PageHasText(0), || cancel.load(Ordering::Acquire))
        });
        let deadline = Instant::now() + NORMAL;
        while !reading.exists() {
            assert!(
                Instant::now() < deadline && !scan.is_finished(),
                "scan request did not reach the helper"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let new_document = fixture("ok", NORMAL);
        // Also release the blocked thread if the foreground open failed.
        cancel.store(true, Ordering::Release);
        assert!(matches!(scan.join().unwrap(), Err(Error::Cancelled)));
        let mut new_document = new_document.expect("the foreground open should preempt the scan");
        assert!(matches!(
            new_document.request(Request::Page(0), || false),
            Ok(Reply::Page(_))
        ));
    });
}

#[test]
fn partial_reply_followed_by_exit_allows_an_explicit_reopen() {
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let mut session = fixture("exit", NORMAL).unwrap();
    assert!(matches!(
        session.request(Request::Page(0), || false),
        Err(Error::Exited)
    ));
    healthy();
}

use pdf_reader::{
    FittedText, Glyph, LayoutNotice, LayoutOrder, MAX_ANCHOR_RECTS, MAX_SEARCH_HITS, PageFacts,
    PageTextLayer, Rect, TEXT_LAYER_VERSION, crop_relative_rect,
};

fn fixture_pdf_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs/superpowers/specs/pdf-fixtures")
        .join(name)
}

fn has_pdfium() -> bool {
    std::env::var_os("WROS_PDFIUM_LIB").is_some() || option_env!("WROS_PDFIUM_LIB").is_some()
}

fn open_fixture_page(name: &str, page: u32) -> (PageFacts, Vec<Glyph>) {
    let file = File::open(fixture_pdf_path(name)).expect("fixture pdf should exist");
    let mut session = Session::open(&file, || false).expect("helper should open fixture pdf");
    let Reply::Page(facts) = session
        .request(Request::Page(page), || false)
        .expect("page facts")
    else {
        panic!("expected Page reply");
    };
    let Reply::Text(glyphs) = session
        .request(Request::Text(page), || false)
        .expect("page text")
    else {
        panic!("expected Text reply");
    };
    (facts, glyphs)
}

fn assert_valid_anchor(
    fitted: &FittedText,
    layer: &PageTextLayer,
    start: usize,
    end: usize,
) -> pdf_reader::AnchorGeometry {
    let anchor = fitted
        .anchor_geometry(layer, start, end)
        .expect("matched span must have anchor geometry");
    assert_eq!(anchor.layer_version, TEXT_LAYER_VERSION);
    assert!(!anchor.rects.is_empty());
    assert!(anchor.rects.len() <= MAX_ANCHOR_RECTS);
    let crop_w = layer.crop.right - layer.crop.left;
    let crop_h = layer.crop.top - layer.crop.bottom;
    for rect in &anchor.rects {
        assert!(rect.left >= -0.01 && rect.bottom >= -0.01);
        assert!(rect.right <= crop_w + 0.01 && rect.top <= crop_h + 0.01);
        assert!(rect.right > rect.left && rect.top > rect.bottom);
    }
    anchor
}

#[test]
fn real_fixtures_preserve_order_accents_ligatures_tables_hanzi_rotation_and_hyphens() {
    if !has_pdfium() {
        return;
    }
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());

    // 01: LaTeX single column with accents, ligatures, and soft hyphens.
    {
        let (facts, glyphs) = open_fixture_page("01-latex-single.pdf", 0);
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        assert!(fitted.is_usable());
        let text = fitted.copy_span(0, fitted.units.len());
        for needle in ["café", "résumé", "niño", "fi", "fl", "ffi"] {
            let hits = fitted.search(needle, MAX_SEARCH_HITS);
            assert!(!hits.is_empty(), "01 missing {needle:?} in {text:?}");
            assert_valid_anchor(&fitted, &layer, hits[0].fitted_start, hits[0].fitted_end);
        }
        // Soft hyphen break in 01: both spellings resolve to the same source span.
        let joined = fitted.search("narrow", MAX_SEARCH_HITS);
        let hyphenated = fitted.search("nar-row", MAX_SEARCH_HITS);
        assert!(!joined.is_empty() && !hyphenated.is_empty());
        assert_eq!(joined[0].source_start, hyphenated[0].source_start);
        assert_eq!(joined[0].source_end, hyphenated[0].source_end);
    }

    // 02: LaTeX two-column layout orders left column strictly before right column.
    {
        let (facts, glyphs) = open_fixture_page("02-latex-twocolumn.pdf", 0);
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        assert!(fitted.is_usable());
        let text = fitted.copy_span(0, fitted.units.len());
        let left_hits = fitted.search("Left column", MAX_SEARCH_HITS);
        let right_hits = fitted.search("Right column", MAX_SEARCH_HITS);
        assert!(!left_hits.is_empty(), "02 missing Left column in {text:?}");
        assert!(
            !right_hits.is_empty(),
            "02 missing Right column in {text:?}"
        );
        assert!(
            left_hits[0].fitted_start < right_hits[0].fitted_start,
            "left column must precede right column"
        );
        assert_valid_anchor(
            &fitted,
            &layer,
            right_hits[0].fitted_start,
            right_hits[0].fitted_end,
        );
    }

    // 03: LibreOffice Word document with bullets and a 3-column table.
    {
        let (facts, glyphs) = open_fixture_page("03-libreoffice-word.pdf", 0);
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        assert!(fitted.is_usable());
        for needle in ["PDFium", "hayro", "Apache-2.0"] {
            let hits = fitted.search(needle, MAX_SEARCH_HITS);
            assert!(!hits.is_empty(), "03 missing {needle:?}");
            assert_valid_anchor(&fitted, &layer, hits[0].fitted_start, hits[0].fitted_end);
        }
    }

    // 04: Simplified Chinese (wide Hanzi) + English + digits.
    {
        let (facts, glyphs) = open_fixture_page("04-zh-hans-cid.pdf", 0);
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        assert!(fitted.is_usable());
        let text = fitted.copy_span(0, fitted.units.len());
        let hits = fitted.search("中文", MAX_SEARCH_HITS);
        assert!(!hits.is_empty(), "04 missing 中文 in {text:?}");
        assert_valid_anchor(&fitted, &layer, hits[0].fitted_start, hits[0].fitted_end);
    }

    // 05: Vertical Traditional Chinese.
    {
        let (facts, glyphs) = open_fixture_page("05-zh-hant-vertical.pdf", 0);
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        assert!(fitted.is_usable());
        assert_eq!(fitted.order, LayoutOrder::Uncertain(LayoutNotice::Vertical));
        let text = fitted.copy_span(0, fitted.units.len());
        assert!(
            text.chars()
                .any(|ch| ('\u{4E00}'..='\u{9FFF}').contains(&ch)),
            "05 expected vertical Hanzi in {text:?}"
        );
        let first_hanzi = fitted
            .units
            .iter()
            .position(|u| ('\u{4E00}'..='\u{9FFF}').contains(&u.ch))
            .expect("hanzi unit");
        assert_valid_anchor(&fitted, &layer, first_hanzi, first_hanzi + 1);
    }

    // 06: 90-degree rotated page keeps reading order and crop-relative anchors.
    {
        let (facts, glyphs) = open_fixture_page("06-rotated-90.pdf", 0);
        assert_eq!(facts.rotation, 1);
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        assert!(fitted.is_usable());
        let text = fitted.copy_span(0, fitted.units.len());
        let hits = fitted.search("rotated", MAX_SEARCH_HITS);
        assert!(!hits.is_empty(), "06 missing rotated in {text:?}");
        assert_valid_anchor(&fitted, &layer, hits[0].fitted_start, hits[0].fitted_end);
    }

    // 07: Hard vs. soft hyphen breaks, search aliases, conservative copy, unchanged mid-line
    // hyphens, deduplication, and equal crop-relative anchor geometry.
    {
        let (facts, glyphs) = open_fixture_page("07-hard-hyphen-break.pdf", 0);
        let layer = PageTextLayer::from_page(&facts, glyphs);
        let fitted = FittedText::project(&layer);
        assert!(fitted.is_usable());

        let i18n_joined = fitted.search("internationalization", MAX_SEARCH_HITS);
        let i18n_hyphen = fitted.search("interna-tionalization", MAX_SEARCH_HITS);
        assert_eq!(i18n_joined.len(), 1);
        assert_eq!(i18n_hyphen.len(), 1);
        assert_eq!(i18n_joined[0].source_start, i18n_hyphen[0].source_start);
        assert_eq!(i18n_joined[0].source_end, i18n_hyphen[0].source_end);
        assert_eq!(
            fitted.copy_span(i18n_joined[0].fitted_start, i18n_joined[0].fitted_end),
            "interna-tionalization"
        );
        let anchor_a = assert_valid_anchor(
            &fitted,
            &layer,
            i18n_joined[0].fitted_start,
            i18n_joined[0].fitted_end,
        );
        let anchor_b = assert_valid_anchor(
            &fitted,
            &layer,
            i18n_hyphen[0].fitted_start,
            i18n_hyphen[0].fitted_end,
        );
        assert_eq!(anchor_a, anchor_b);

        let wk_hyphen = fitted.search("well-known", MAX_SEARCH_HITS);
        let wk_joined = fitted.search("wellknown", MAX_SEARCH_HITS);
        assert_eq!(wk_hyphen.len(), 1);
        assert_eq!(wk_joined.len(), 1);
        assert_eq!(wk_hyphen[0].source_start, wk_joined[0].source_start);
        assert_eq!(wk_hyphen[0].source_end, wk_joined[0].source_end);
        assert_eq!(
            fitted.copy_span(wk_hyphen[0].fitted_start, wk_hyphen[0].fitted_end),
            "well-known"
        );
        let wk_anchor_a = assert_valid_anchor(
            &fitted,
            &layer,
            wk_hyphen[0].fitted_start,
            wk_hyphen[0].fitted_end,
        );
        let wk_anchor_b = assert_valid_anchor(
            &fitted,
            &layer,
            wk_joined[0].fitted_start,
            wk_joined[0].fitted_end,
        );
        assert_eq!(wk_anchor_a, wk_anchor_b);

        // Literal mid-line hyphens stay literal and do not alias to unhyphenated spellings.
        assert_eq!(fitted.search("self-contained", MAX_SEARCH_HITS).len(), 1);
        assert!(fitted.search("selfcontained", MAX_SEARCH_HITS).is_empty());
        assert_eq!(fitted.search("read-only", MAX_SEARCH_HITS).len(), 1);
        assert!(fitted.search("readonly", MAX_SEARCH_HITS).is_empty());
    }
}

#[test]
fn synthetic_crop_uncertain_order_bounded_hyphens_and_anchor_coalescing() {
    // Cropped page clamping.
    let crop = Rect {
        left: 50.0,
        bottom: 100.0,
        right: 250.0,
        top: 400.0,
    };
    let clipped = crop_relative_rect(
        Rect {
            left: 40.0,
            bottom: 120.0,
            right: 80.0,
            top: 140.0,
        },
        crop,
    )
    .expect("partially overlapping rect should clamp");
    assert_eq!(clipped.left, 0.0);
    assert_eq!(clipped.bottom, 20.0);
    assert_eq!(clipped.right, 30.0);
    assert_eq!(clipped.top, 40.0);
    assert!(
        crop_relative_rect(
            Rect {
                left: 0.0,
                bottom: 0.0,
                right: 40.0,
                top: 40.0,
            },
            crop
        )
        .is_none()
    );

    // Uncertain order when multiple source lines jump wildly in Y without clean columns.
    let facts = PageFacts {
        crop: Rect {
            left: 0.0,
            bottom: 0.0,
            right: 600.0,
            top: 800.0,
        },
        width: 600.0,
        height: 800.0,
        rotation: 0,
        label: None,
        images: false,
        other_content: false,
    };
    let mut glyphs = Vec::new();
    let mut off = 0u32;
    for (idx, y) in [200.0f32, 700.0, 150.0, 650.0, 100.0, 600.0]
        .iter()
        .enumerate()
    {
        for (c_idx, ch) in format!("Line{idx}").chars().enumerate() {
            glyphs.push(Glyph {
                offset: off,
                value: ch,
                generated: false,
                bounds: Some(Rect {
                    left: 50.0 + (c_idx as f32) * 30.0,
                    bottom: *y,
                    right: 78.0 + (c_idx as f32) * 30.0,
                    top: *y + 14.0,
                }),
            });
            off += 1;
        }
        glyphs.push(Glyph {
            offset: off,
            value: '\n',
            generated: true,
            bounds: None,
        });
        off += 1;
    }
    let layer = PageTextLayer::from_page(&facts, glyphs);
    let fitted = FittedText::project(&layer);
    assert_eq!(
        fitted.order,
        LayoutOrder::Uncertain(LayoutNotice::UncertainOrder)
    );
    let (src_start, src_end) = fitted
        .source_span(0, fitted.units.len())
        .expect("source span");
    assert!(fitted.fitted_span_for_source(src_start, src_end).is_some());
    assert!(layer.approx_bytes() > 0 && fitted.approx_bytes() > 0);
    assert!(!LayoutNotice::UncertainOrder.message().is_empty());

    // Bounded hyphen search: 64 consecutive U+0002 markers finish quickly and cap anchor rects.
    let mut hyp_glyphs = Vec::new();
    let mut offset = 0u32;
    for line in 0..80u32 {
        let y = 780.0 - (line as f32) * 9.0;
        hyp_glyphs.push(Glyph {
            offset,
            value: 'a',
            generated: false,
            bounds: Some(Rect {
                left: 20.0,
                bottom: y,
                right: 28.0,
                top: y + 7.0,
            }),
        });
        offset += 1;
        hyp_glyphs.push(Glyph {
            offset,
            value: '\u{2}',
            generated: false,
            bounds: Some(Rect {
                left: 28.0,
                bottom: y,
                right: 34.0,
                top: y + 7.0,
            }),
        });
        offset += 1;
    }
    let hyp_layer = PageTextLayer::from_page(&facts, hyp_glyphs);
    let hyp_fitted = FittedText::project(&hyp_layer);
    let start_time = Instant::now();
    let _ = hyp_fitted.search("aaaaaaaaaaaaaaaab", MAX_SEARCH_HITS);
    assert!(start_time.elapsed() < Duration::from_secs(1));
    let anchor = hyp_fitted
        .anchor_geometry(&hyp_layer, 0, hyp_fitted.units.len())
        .expect("anchor");
    assert!(anchor.rects.len() <= MAX_ANCHOR_RECTS);
}
#[test]
fn metadata_rejects_oversize_frames_fields_and_lists() {
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    for mode in ["oversize", "long-field", "long-list"] {
        let mut session = fixture(mode, NORMAL).unwrap();
        assert!(matches!(
            session.request(Request::Metadata, || false),
            Err(Error::InvalidReply)
        ));
    }
}

#[test]
fn metadata_request_accepts_valid_json_and_rejects_control_chars() {
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    let mut session = fixture("ok", NORMAL).unwrap();
    let Reply::Metadata(meta) = session.request(Request::Metadata, || false).unwrap() else {
        panic!("missing metadata reply");
    };
    assert_eq!(meta.info.title.as_deref(), Some("Info Title"));
    assert_eq!(meta.info.author.as_deref(), Some("Ada Lovelace"));
    assert_eq!(
        meta.info.creation_date.as_deref(),
        Some("D:20240501120000Z")
    );
    assert_eq!(meta.xmp.title.as_deref(), Some("XMP Title"));
    assert_eq!(meta.xmp.doi.as_deref(), Some("10.1000/xyz"));
    assert!(!meta.image_only);
    drop(session);

    let mut bad = fixture("bad-metadata", NORMAL).unwrap();
    assert!(matches!(
        bad.request(Request::Metadata, || false),
        Err(Error::InvalidReply)
    ));
    drop(bad);
    healthy();
}

fn synthetic_pdf_with_metadata(info: Option<&str>, xmp: Option<&str>, image_only: bool) -> Vec<u8> {
    use std::fmt::Write;

    let mut objects: Vec<String> = Vec::new();
    let xmp_ref = if xmp.is_some() {
        " /Metadata 6 0 R"
    } else {
        ""
    };
    objects.push(format!("<< /Type /Catalog /Pages 2 0 R{xmp_ref} >>"));
    objects.push("<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into());
    objects.push(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] \
         /Resources << /Font << /F1 4 0 R >> /XObject << /Im 5 0 R >> >> \
         /Contents 7 0 R >>"
            .into(),
    );
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
    let img_data = "00>";
    objects.push(format!(
        "<< /Length {} /Type /XObject /Subtype /Image /Width 1 /Height 1 \
         /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /ASCIIHexDecode >>\nstream\n{img_data}\nendstream",
        img_data.len()
    ));
    if let Some(packet) = xmp {
        objects.push(format!(
            "<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{packet}\nendstream",
            packet.len()
        ));
    } else {
        objects.push("<< >>".into());
    }
    let content = if image_only {
        "q 40 0 0 40 30 300 cm /Im Do Q"
    } else {
        "BT /F1 14 Tf 30 360 Td (Hello from WrOS PDF metadata test.) Tj ET"
    };
    objects.push(format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    ));
    let info_ref = if let Some(dict) = info {
        objects.push(format!("<< {dict} >>"));
        format!(" /Info {} 0 R", objects.len())
    } else {
        String::new()
    };

    let mut pdf = "%PDF-1.4\n".to_owned();
    let mut offsets = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{obj}\nendobj", i + 1).unwrap();
    }
    let xref = pdf.len();
    let count = offsets.len() + 1;
    writeln!(pdf, "xref\n0 {count}\n0000000000 65535 f ").unwrap();
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        pdf,
        "trailer\n<< /Size {count} /Root 1 0 R{info_ref} >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    pdf.into_bytes()
}

#[test]
fn real_helper_reads_info_xmp_contradictions_and_image_only_flag() {
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if !has_pdfium() {
        return;
    }
    let xmp = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
          xmlns:dc="http://purl.org/dc/elements/1.1/"
          xmlns:xmp="http://ns.adobe.com/xap/1.0/"
          xmlns:prism="http://prismstandard.org/namespaces/basic/2.0/">
  <rdf:Description rdf:about="">
   <dc:title><rdf:Alt><rdf:li xml:lang="x-default">XMP Book &amp; Notes</rdf:li></rdf:Alt></dc:title>
   <dc:creator><rdf:Seq><rdf:li>Octavia Butler</rdf:li></rdf:Seq></dc:creator>
   <dc:publisher>Beacon Press</dc:publisher>
   <dc:date>1979</dc:date>
   <xmp:CreateDate>2024-03-10T09:00:00Z</xmp:CreateDate>
   <prism:doi>10.1234/kindred.1979</prism:doi>
   <prism:isbn>9780807083697</prism:isbn>
   <prism:edition>25th Anniversary</prism:edition>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;
    let bytes = synthetic_pdf_with_metadata(
        Some("/Title (Info Book Title) /Author (O. E. Butler) /CreationDate (D:20240310090000Z)"),
        Some(xmp),
        false,
    );
    let tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(tmp.path(), &bytes).unwrap();
    let ro = File::open(tmp.path()).unwrap();
    let mut session = Session::open(&ro, || false).unwrap();
    let Reply::Metadata(meta) = session.request(Request::Metadata, || false).unwrap() else {
        panic!("expected metadata reply");
    };
    assert_eq!(meta.info.title.as_deref(), Some("Info Book Title"));
    assert_eq!(meta.info.author.as_deref(), Some("O. E. Butler"));
    assert_eq!(
        meta.info.creation_date.as_deref(),
        Some("D:20240310090000Z")
    );
    assert_eq!(meta.xmp.title.as_deref(), Some("XMP Book & Notes"));
    assert_eq!(meta.xmp.creators, vec!["Octavia Butler"]);
    assert_eq!(meta.xmp.publisher.as_deref(), Some("Beacon Press"));
    assert_eq!(meta.xmp.date.as_deref(), Some("1979"));
    assert_eq!(meta.xmp.doi.as_deref(), Some("10.1234/kindred.1979"));
    assert_eq!(meta.xmp.isbn.as_deref(), Some("9780807083697"));
    assert_eq!(meta.xmp.edition.as_deref(), Some("25th Anniversary"));
    assert!(!meta.image_only);
    drop(session);

    let scan_bytes = synthetic_pdf_with_metadata(None, None, true);
    let scan_tmp = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(scan_tmp.path(), &scan_bytes).unwrap();
    let scan_ro = File::open(scan_tmp.path()).unwrap();
    let mut scan_session = Session::open(&scan_ro, || false).unwrap();
    let Reply::Metadata(scan_meta) = scan_session.request(Request::Metadata, || false).unwrap()
    else {
        panic!("expected metadata reply");
    };
    assert!(scan_meta.image_only);
}

#[test]
fn rc36_cr256_4952765919_page_has_text_ignores_glyphs_outside_crop_box() {
    if !has_pdfium() {
        return;
    }
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    use std::fmt::Write as _;

    // Place a single glyph at (200, 300), outside /CropBox [0 0 100 100].
    let content = "BT /F1 12 Tf 200 300 Td (X) Tj ET";
    let objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /CropBox [0 0 100 100]          /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .into(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = vec![0usize];
    for (idx, body) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        let _ = writeln!(pdf, "{} 0 obj\n{body}\nendobj", idx + 1);
    }
    let xref_pos = pdf.len();
    let _ = writeln!(pdf, "xref\n0 {}", objects.len() + 1);
    pdf.push_str("0000000000 65535 f \n");
    for off in &offsets[1..] {
        let _ = writeln!(pdf, "{off:010} 00000 n ");
    }
    let _ = write!(
        pdf,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
        objects.len() + 1
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("outside-crop.pdf");
    std::fs::write(&path, pdf.as_bytes()).unwrap();
    let file = File::open(&path).unwrap();
    let mut session = Session::open(&file, || false).unwrap();
    let Reply::PageHasText(has_text) = session.request(Request::PageHasText(0), || false).unwrap()
    else {
        panic!("expected PageHasText reply");
    };
    assert!(
        !has_text,
        "glyph strictly outside CropBox must not count as selectable text"
    );
}

#[test]
fn nrev_141_005_page_has_text_finds_visible_word_after_4096_off_crop_chars() {
    if !has_pdfium() {
        return;
    }
    let _serial = TEST_WORKER.lock().unwrap_or_else(|e| e.into_inner());
    use std::fmt::Write as _;

    // Place 4,096 off-crop glyphs at (200, 300), outside /CropBox [0 0 100 100],
    // followed by a visible word inside /CropBox at (10, 50).
    let off_crop = "X".repeat(4096);
    let content =
        format!("BT /F1 12 Tf 200 300 Td ({off_crop}) Tj ET\nBT /F1 12 Tf 10 50 Td (Hello) Tj ET");
    let objects: Vec<String> = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /CropBox [0 0 100 100] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .into(),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
    ];
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = vec![0usize];
    for (idx, body) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        let _ = writeln!(pdf, "{} 0 obj\n{body}\nendobj", idx + 1);
    }
    let xref_pos = pdf.len();
    let _ = writeln!(pdf, "xref\n0 {}", objects.len() + 1);
    pdf.push_str("0000000000 65535 f \n");
    for off in &offsets[1..] {
        let _ = writeln!(pdf, "{off:010} 00000 n ");
    }
    let _ = write!(
        pdf,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
        objects.len() + 1
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("late-visible-crop.pdf");
    std::fs::write(&path, pdf.as_bytes()).unwrap();
    let file = File::open(&path).unwrap();
    let mut session = Session::open(&file, || false).unwrap();
    let Reply::PageHasText(has_text) = session.request(Request::PageHasText(0), || false).unwrap()
    else {
        panic!("expected PageHasText reply");
    };
    assert!(
        has_text,
        "visible word inside CropBox after 4,096 off-crop chars must be found"
    );
}
