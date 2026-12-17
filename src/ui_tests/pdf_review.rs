use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::library::{Edition, Media, MediaKind, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};

use super::*;
use crate::app::read::pdf::review::{MediaPurpose, MediaTarget};
use crate::catalogue::fetch::FixtureFetch;
use crate::catalogue::review::{
    ExtractedInfo, ExtractedMetadata, ExtractedXmp, FileStatus, StagedMedia, stage_local_media,
};

fn minimal_pdf() -> Vec<u8> {
    let mut pdf = String::from("%PDF-1.4\n");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>",
    ];
    let mut offsets = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", i + 1));
    }
    let xref = pdf.len();
    let count = offsets.len() + 1;
    pdf.push_str(&format!("xref\n0 {count}\n0000000000 65535 f \n"));
    for offset in offsets {
        pdf.push_str(&format!("{offset:010} 00000 n \n"));
    }
    pdf.push_str(&format!(
        "trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
    ));
    pdf.into_bytes()
}

fn open_read_desk(tag: &str, library: &Path, cache: &Path, profile: &Path) -> Desk {
    let mut desk = Desk::open(book(tag, true), 120, 35);
    desk.app
        .commonplace
        .set_paths(library.to_path_buf(), cache.to_path_buf());
    desk.app
        .commonplace
        .set_epub_data_dir(profile.to_path_buf());
    desk.app.set_pdf_data_dir(profile.to_path_buf());
    desk.press(key_named("Super+2"));
    desk
}

fn wait_for_msg_or_screen(desk: &mut Desk, needle: &str) {
    let until = Instant::now() + Duration::from_secs(5);
    while !desk.shows(needle) && !desk.app.msg.contains(needle) {
        desk.app.tick_deck();
        desk.draw();
        assert!(
            Instant::now() < until,
            "Missing {needle:?}; msg={:?}; rows={:?}",
            desk.app.msg,
            desk.rows()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn review_existing_edition_preserves_credits_untouched() {
    let _serial = super::pdf::PDF_UI_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");

    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let mut bib = bibliography_for_work(Builtin::Book, "Original Edition Title", &[]);
    bib.insert("publisher".into(), serde_json::json!("Original Press"));
    bib.insert(
        "issued".into(),
        serde_json::json!({ "date-parts": [[1984]] }),
    );
    let key = store
        .create_work(Place::default(), Edition::new(bib, 0))
        .unwrap();
    let second = store
        .create_work(
            Place::default(),
            Edition::new(
                bibliography_for_work(Builtin::Book, "Second edition", &[]),
                1,
            ),
        )
        .unwrap();
    drop(store);

    let pdf_path = data.path().join("attachment.pdf");
    fs::write(&pdf_path, minimal_pdf()).unwrap();
    let staged = stage_local_media(&library, &pdf_path, &AtomicBool::new(false)).unwrap();

    let mut desk = open_read_desk("pdf-review-existing", &library, &cache, &profile);
    let target = MediaTarget {
        project: desk.root.clone(),
        purpose: MediaPurpose::Add(Some(key)),
    };
    desk.app.review_staged_media(target, staged);
    desk.draw();
    assert!(desk.shows("Original Edition Title"));

    desk.key(KeyCode::Char('S'));
    desk.draw();
    assert!(desk.app.msg.contains("saved"), "{}", desk.app.msg);
    let staged = stage_local_media(&library, &pdf_path, &AtomicBool::new(false)).unwrap();
    desk.app.review_staged_media(
        MediaTarget {
            project: desk.root.clone(),
            purpose: MediaPurpose::Add(Some(second)),
        },
        staged,
    );
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Attach a reference to the same file"));
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Enter);

    drop(desk);
    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let shared = store.edition(second).unwrap().unwrap();
    let edition = store.edition(key).unwrap().unwrap();
    assert_eq!(edition.files.len(), 1);
    assert_eq!(shared.files, edition.files);
    let files = store.media_attachments(key).unwrap();
    let readable = files[0].filed_path.as_ref().unwrap();
    assert!(readable.starts_with("Books/"));
    assert_eq!(fs::read(library.join(readable)).unwrap(), minimal_pdf());
    assert_eq!(edition.files[0].name, "attachment.pdf");
    assert_eq!(edition.files[0].kind, MediaKind::Pdf);
    assert_eq!(
        edition.bibliography.get("title").and_then(|v| v.as_str()),
        Some("Original Edition Title")
    );
    assert_eq!(
        edition
            .bibliography
            .get("publisher")
            .and_then(|v| v.as_str()),
        Some("Original Press")
    );
}

#[test]
fn review_blocked_pdf_requires_explicit_keep_file_before_saving() {
    let _serial = super::pdf::PDF_UI_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");
    fs::create_dir_all(&library).unwrap();

    let pdf_path = data.path().join("locked.pdf");
    fs::write(&pdf_path, minimal_pdf()).unwrap();
    let mut staged = stage_local_media(&library, &pdf_path, &AtomicBool::new(false)).unwrap();
    staged.status = FileStatus::PasswordProtected;

    let mut desk = open_read_desk("pdf-review-blocked", &library, &cache, &profile);
    let target = MediaTarget {
        project: desk.root.clone(),
        purpose: MediaPurpose::Add(None),
    };
    desk.app.review_staged_media(target, staged);
    desk.draw();
    // Choose "Create new work and edition" (row 0)
    desk.key(KeyCode::Enter);
    desk.draw();
    assert!(desk.shows("Keep file"));

    // Pressing S before K must NOT save and must stay in review.
    desk.key(KeyCode::Char('S'));
    desk.draw();
    assert!(desk.shows("Keep file"));
    assert!(desk.app.msg.contains("Keep file"));

    // Press K to explicitly Keep file, then S to save.
    desk.key(KeyCode::Char('K'));
    desk.draw();
    desk.key(KeyCode::Char('S'));
    desk.draw();
    drop(desk);

    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let editions = store.find_editions("", 10).unwrap();
    assert_eq!(editions.len(), 1);
    assert_eq!(editions[0].1.files.len(), 1);
    assert_eq!(editions[0].1.files[0].name, "locked.pdf");
}

#[test]
fn review_cancel_and_lookup_preview_opt_in_make_zero_requests_and_save_nothing() {
    let _serial = super::pdf::PDF_UI_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");
    fs::create_dir_all(&library).unwrap();

    let fetch = Arc::new(FixtureFetch::new().reply(
        "https://api.crossref.org/works/",
        200,
        r#"{"message":{"DOI":"10.1000/test","title":["Remote"],"publisher":"Remote Press"}}"#,
    ));
    let staged = StagedMedia::synthetic(
        Media {
            sha256: "0123456789abcdef".repeat(4),
            size: 128,
            name: "sample.pdf".into(),
            kind: MediaKind::Pdf,
        },
        FileStatus::Readable { pages: 1 },
        Some(ExtractedMetadata {
            info: ExtractedInfo {
                title: Some("Local Sample".into()),
                ..Default::default()
            },
            xmp: ExtractedXmp {
                doi: Some("10.1000/test".into()),
                ..Default::default()
            },
            image_only: false,
        }),
    );

    let mut desk = open_read_desk("pdf-review-cancel", &library, &cache, &profile);
    desk.app.catalogue_fetch = fetch.clone();
    desk.app.catalogue_on = true;
    let target = MediaTarget {
        project: desk.root.clone(),
        purpose: MediaPurpose::Add(None),
    };
    desk.app.review_staged_media(target, staged);
    desk.draw();
    // Choose new work
    desk.key(KeyCode::Enter);
    desk.draw();
    // Open Look up details preview
    desk.key(KeyCode::Char('L'));
    desk.draw();
    assert!(desk.shows("Crossref"));
    assert!(fetch.requests().is_empty());

    // CR249-063: first Esc closes lookup preview back to review form;
    // second Esc closes review back to Library, with zero requests.
    desk.key(KeyCode::Esc);
    desk.draw();
    assert!(
        !desk.shows("Crossref"),
        "first Esc should close lookup preview: {:?}",
        desk.rows()
    );
    assert!(
        desk.shows("Local Sample"),
        "first Esc should return to the review form: {:?}",
        desk.rows()
    );
    desk.key(KeyCode::Esc);
    desk.draw();
    assert!(
        !desk.shows("Local Sample"),
        "second Esc should close review and return to Library: {:?}",
        desk.rows()
    );
    assert!(
        !desk.shows("Review details"),
        "second Esc should clear the review overlay: {:?}",
        desk.rows()
    );
    assert!(
        desk.shows("Enter Editions") && desk.shows("0 works"),
        "second Esc should return to the Library works view: {:?}",
        desk.rows()
    );
    assert!(fetch.requests().is_empty());
    drop(desk);

    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    assert!(store.find_editions("", 10).unwrap().is_empty());
}

#[test]
fn review_explicit_lookup_fills_blanks_and_f1_opens_pdf_help() {
    let _serial = super::pdf::PDF_UI_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");
    fs::create_dir_all(&library).unwrap();

    let fetch = Arc::new(FixtureFetch::new().reply(
        "https://api.crossref.org/works/10.1000%2Fxyz",
        200,
        r#"{"message":{"DOI":"10.1000/xyz","type":"journal-article","title":["Remote Title"],"author":[{"given":"Ada","family":"Lovelace"}],"publisher":"Analytical Press","issued":{"date-parts":[[1843]]}}}"#,
    ));

    let pdf_path = data.path().join("paper.pdf");
    fs::write(&pdf_path, minimal_pdf()).unwrap();
    let mut staged = stage_local_media(&library, &pdf_path, &AtomicBool::new(false)).unwrap();
    staged.metadata = Some(ExtractedMetadata {
        info: ExtractedInfo {
            title: Some("Local Paper".into()),
            ..Default::default()
        },
        xmp: ExtractedXmp {
            doi: Some("10.1000/xyz".into()),
            ..Default::default()
        },
        image_only: false,
    });

    let mut desk = open_read_desk("pdf-review-lookup", &library, &cache, &profile);
    desk.app.catalogue_fetch = fetch.clone();
    desk.app.catalogue_on = true;
    let target = MediaTarget {
        project: desk.root.clone(),
        purpose: MediaPurpose::Add(None),
    };
    desk.app.review_staged_media(target, staged);
    desk.draw();
    desk.key(KeyCode::Enter);
    desk.draw();

    // F1 opens the Read a PDF help article.
    desk.key(KeyCode::F(1));
    desk.draw();
    assert!(desk.shows("Read a PDF"));
    desk.key(KeyCode::Esc);
    desk.draw();

    // L opens preview; zero requests until Enter.
    desk.key(KeyCode::Char('L'));
    desk.draw();
    assert!(desk.shows("Crossref"));
    assert!(fetch.requests().is_empty());

    // Enter confirms lookup; wait for Crossref reply to prefill blank Publisher.
    desk.key(KeyCode::Enter);
    wait_for_msg_or_screen(&mut desk, "Analytical Press");
    let reqs = fetch.requests();
    assert_eq!(reqs.len(), 1);
    assert!(reqs[0].contains("10.1000"));
    assert!(!reqs[0].contains("paper.pdf"));

    // Save to Library and verify Publisher came from Crossref while Local Paper title stayed.
    desk.key(KeyCode::Char('S'));
    desk.draw();
    drop(desk);

    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let editions = store.find_editions("", 10).unwrap();
    assert_eq!(editions.len(), 1);
    assert_eq!(
        editions[0]
            .1
            .bibliography
            .get("title")
            .and_then(|v| v.as_str()),
        Some("Local Paper")
    );
    assert_eq!(
        editions[0]
            .1
            .bibliography
            .get("publisher")
            .and_then(|v| v.as_str()),
        Some("Analytical Press")
    );
}

#[test]
fn slow_open_library_resolution_cannot_overwrite_later_crossref_choice() {
    let _serial = super::pdf::PDF_UI_TEST
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let cache = data.path().join("cache");
    let profile = data.path().join("profile");
    fs::create_dir_all(&library).unwrap();

    let ol_body = r#"{"docs":[{"title":"Open Library Stale Title","author_name":["Stale Author"],"author_key":["OL1A"],"first_publish_year":1979,"publisher":["Stale OL Press"],"key":"/works/OL1W","edition_count":3}]}"#;
    let cr_body = r#"{"message":{"items":[{"DOI":"10.1000/latest","type":"journal-article","title":["Crossref Latest Title"],"author":[{"given":"Ada","family":"Lovelace"}],"publisher":"Crossref Press","issued":{"date-parts":[[2024]]}}]}}"#;
    let author_body = r#"{"personal_name":"Stale, Author"}"#;

    struct GatedFetch {
        inner: FixtureFetch,
        gate_prefix: &'static str,
        started: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
        release: std::sync::Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        finished: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
    }

    impl crate::catalogue::fetch::Fetch for GatedFetch {
        fn fetch(
            &self,
            request: &crate::catalogue::fetch::Request,
        ) -> anyhow::Result<crate::catalogue::fetch::Response> {
            let gated = request.url.starts_with(self.gate_prefix);
            if gated {
                if let Some(tx) = self.started.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                if let Some(rx) = self.release.lock().unwrap().take() {
                    let _ = rx.recv_timeout(Duration::from_secs(5));
                }
            }
            let result = self.inner.fetch(request);
            if gated && let Some(tx) = self.finished.lock().unwrap().take() {
                let _ = tx.send(());
            }
            result
        }
    }

    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (finished_tx, finished_rx) = std::sync::mpsc::channel();
    let fetch = Arc::new(GatedFetch {
        inner: FixtureFetch::new()
            .reply("https://openlibrary.org/search.json", 200, ol_body)
            .reply("https://api.crossref.org/works?", 200, cr_body)
            .reply(
                "https://openlibrary.org/authors/OL1A.json",
                200,
                author_body,
            ),
        gate_prefix: "https://openlibrary.org/authors/OL1A.json",
        started: std::sync::Mutex::new(Some(started_tx)),
        release: std::sync::Mutex::new(Some(release_rx)),
        finished: std::sync::Mutex::new(Some(finished_tx)),
    });

    let pdf_path = data.path().join("study.pdf");
    fs::write(&pdf_path, minimal_pdf()).unwrap();
    let staged = stage_local_media(&library, &pdf_path, &AtomicBool::new(false)).unwrap();

    let mut desk = open_read_desk("pdf-review-race", &library, &cache, &profile);
    desk.app.catalogue_fetch = fetch.clone();
    desk.app.catalogue_on = true;
    let target = MediaTarget {
        project: desk.root.clone(),
        purpose: MediaPurpose::Add(None),
    };
    desk.app.review_staged_media(target, staged);
    desk.draw();
    // Choose "Create new Library edition"
    desk.key(KeyCode::Enter);
    desk.draw();

    // Type a custom Publisher (field index 4: Title=0, Author=1, Type=2, Year=3, Publisher=4)
    for _ in 0..4 {
        desk.key(KeyCode::Down);
    }
    desk.key(KeyCode::Char('e'));
    for ch in "Typed Press".chars() {
        desk.key(KeyCode::Char(ch));
    }
    desk.key(KeyCode::Enter);
    desk.draw();

    // Search both providers
    desk.key(KeyCode::Char('L'));
    desk.draw();
    desk.key(KeyCode::Enter);
    wait_for_msg_or_screen(&mut desk, "candidate");

    let baseline_refs = Arc::strong_count(&fetch);
    // Open candidates list (C)
    desk.key(KeyCode::Char('c'));
    desk.draw();

    // Find which candidate is Open Library and pick it first (starts async author resolve).
    let ol_first = desk.app.review_candidates_providers();
    assert_eq!(
        ol_first.len(),
        2,
        "expected both Open Library and Crossref candidates: {ol_first:?}"
    );
    let ol_idx = ol_first.iter().position(|p| *p == "Open Library").unwrap();
    let cr_idx = ol_first.iter().position(|p| *p == "Crossref").unwrap();

    for _ in 0..ol_idx {
        desk.key(KeyCode::Down);
    }
    desk.key(KeyCode::Enter);
    desk.draw();
    assert!(
        desk.app.msg.contains("Resolving author names"),
        "expected async Open Library resolve, got: {}",
        desk.app.msg
    );
    started_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("Open Library author fetch should be in flight");

    // Before Open Library finishes, reopen candidates and pick Crossref (synchronous Ready).
    desk.key(KeyCode::Char('c'));
    desk.draw();
    if cr_idx > ol_idx {
        for _ in 0..(cr_idx - ol_idx) {
            desk.key(KeyCode::Down);
        }
    } else {
        for _ in 0..(ol_idx - cr_idx) {
            desk.key(KeyCode::Up);
        }
    }
    desk.key(KeyCode::Enter);
    desk.draw();
    assert!(
        desk.app.msg.contains("Applied Crossref details"),
        "expected Crossref Ready apply, got: {}",
        desk.app.msg
    );

    // CR249-078 / CR256-4952765982: deterministically release the gated Open Library
    // author lookup after Crossref is selected, wait until the resolver thread finishes
    // sending its reply and drops its Fetch handle, then tick the open review before saving.
    release_tx.send(()).unwrap();
    finished_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("Open Library author fetch should finish");
    let wait_start = std::time::Instant::now();
    while Arc::strong_count(&fetch) > baseline_refs && wait_start.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        Arc::strong_count(&fetch),
        baseline_refs,
        "stale Open Library resolver thread should finish and send before ticking"
    );
    desk.app.tick_deck();
    desk.draw();
    assert!(
        desk.shows("Crossref Latest Title"),
        "stale Open Library reply must not replace Crossref title on the open review: {:?}",
        desk.rows()
    );

    // Save to Library and verify Crossref won while typed Publisher stayed untouched.
    desk.key(KeyCode::Char('S'));
    desk.draw();
    drop(desk);

    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let editions = store.find_editions("", 10).unwrap();
    assert_eq!(editions.len(), 1);
    let bib = &editions[0].1.bibliography;
    assert_eq!(
        bib.get("title").and_then(|v| v.as_str()),
        Some("Crossref Latest Title"),
        "slow Open Library reply must not overwrite Crossref title: {bib:?}"
    );
    assert_eq!(
        bib.get("container-title")
            .or_else(|| bib.get("publisher"))
            .and_then(|v| v.as_str()),
        Some("Typed Press"),
        "typed Publisher/Journal must never be overwritten: {bib:?}"
    );
    assert_eq!(
        bib.get("issued")
            .and_then(|v| v.get("date-parts"))
            .and_then(|v| v.get(0))
            .and_then(|v| v.get(0))
            .and_then(|v| v.as_i64()),
        Some(2024),
        "slow Open Library reply must not overwrite Crossref year: {bib:?}"
    );
    let author_family = bib
        .get("author")
        .and_then(|v| v.get(0))
        .and_then(|v| v.get("family"))
        .and_then(|v| v.as_str());
    assert_eq!(
        author_family,
        Some("Lovelace"),
        "slow Open Library reply must not overwrite Crossref author: {bib:?}"
    );
}
