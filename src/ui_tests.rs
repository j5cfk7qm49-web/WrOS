//! The whole desk, driven the way a writer drives it: keys go through the same
//! routing as the running app (`on_key`), and every press is followed by a
//! real frame drawn into ratatui's test backend, so what's asserted is what
//! would be on screen. Each test gets a book of its own in a temp dir, and
//! nothing reads or writes ~/.config.

use super::*;
use crate::app::{Setup, ShelfRow};
use grimoire_core::recovery;
use grimoire_core::settings::Settings;
use grimoire_core::spell;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Modifier;
use std::fs;

mod boxes;
mod cork;
#[cfg(target_os = "linux")]
mod epub_capture;
mod from_rc36;
mod keeping;
mod long_runs;
#[cfg(target_os = "linux")]
mod new_book;
#[cfg(target_os = "linux")]
mod pdf;
#[cfg(target_os = "linux")]
mod pdf_capture;
#[cfg(target_os = "linux")]
mod pdf_review;
mod player;
mod player_faults;
mod readers;
mod sessions;
#[cfg(target_os = "linux")]
mod stop_anywhere;
mod welcome;

struct Desk {
    app: App,
    term: Terminal<TestBackend>,
    armed: bool,
    left: bool,
    root: PathBuf,
}

/// What WrOS keeps outside a project goes to a folder of the tests' own, never
/// to that of whoever runs them. Tests with a process of their own choose one.
pub(crate) fn own_data() {
    static SET: std::sync::Once = std::sync::Once::new();
    SET.call_once(|| {
        if let Some(base) = std::env::var_os("GRIMOIRE_UI_SYNCED_TEST_DIR")
            .or_else(|| std::env::var_os("GRIMOIRE_TIMELINE_TEST_DIR"))
            && grimoire_core::paths::data_dir() == PathBuf::from(base).join("data")
        {
            return;
        }
        // A thread can finish while another still needs this process's folder.
        static DIR: std::sync::Mutex<Option<tempfile::TempDir>> = std::sync::Mutex::new(None);
        #[cfg(unix)]
        extern "C" fn clean() {
            if let Ok(mut dir) = DIR.lock() {
                dir.take();
            }
        }
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        assert_eq!(unsafe { libc::atexit(clean) }, 0);
        grimoire_core::paths::set_data_dir(dir.path().to_owned());
        *DIR.lock().unwrap() = Some(dir);
    });
}

/// A new book, scaffolded like `grimoire new`. `seen` makes it look opened
/// before, so it launches on its first scene rather than the guide.
fn book(tag: &str, seen: bool) -> PathBuf {
    own_data();
    let root = std::env::temp_dir().join(format!("grimoire-ui-{tag}-{}", std::process::id()));
    scaffold_book(root, seen)
}

// An extra project that won't be removed by the desk's original project guard.
fn another_book(tag: &str) -> PathBuf {
    own_data();
    scaffold_book(
        grimoire_core::paths::data_dir()
            .join("test-projects")
            .join(tag),
        true,
    )
}

fn scaffold_book(root: PathBuf, seen: bool) -> PathBuf {
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    project::scaffold(&root).unwrap();
    if seen {
        fs::create_dir_all(root.join(".grimoire")).unwrap();
        fs::write(root.join(".grimoire/progress.toml"), "").unwrap();
    }
    root
}

fn first_scene(root: &Path) -> PathBuf {
    let mut ch = root.join("manuscript");
    for _ in 0..2 {
        let mut dirs: Vec<PathBuf> = fs::read_dir(&ch)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
        dirs.sort();
        ch = dirs[0].clone();
    }
    ch.join("01-Scene-One.md")
}

#[test]
fn r4_app_restore_notes_reopens_active_outline() {
    use crate::app::outline::DeskView;
    use grimoire_brain::{bounded_store::PagedBrain, model::Place};

    if !shelf_home("r4_app_restore_notes_reopens_active_outline") {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("restored-outline", true), 95, 30);
    desk.app
        .commonplace
        .set_paths(temp.path().join("Commonplace"), temp.path().join("cache"));
    desk.app.switch_desk_view(DeskView::Outline);
    desk.draw();
    assert!(desk.info().contains("Outline · Today"));
    desk.app
        .deck
        .shell
        .backup
        .back
        .return_notes_for_test(temp.path(), |root| {
            let mut store = PagedBrain::open_library(root, &temp.path().join("old-cache")).unwrap();
            let parent = store
                .ensure_today(chrono::Local::now().date_naive())
                .unwrap();
            store
                .create_note_with_text(
                    Place {
                        parent: Some(parent),
                        after: None,
                    },
                    "A lamp for the ferry",
                )
                .unwrap();
        });
    desk.app.tick_bring_back();
    assert!(
        desk.app.msg.contains("Commonplace is back"),
        "{}",
        desk.app.msg
    );
    desk.draw();
    assert!(desk.shows("A lamp for the ferry"));
}

#[test]
fn outline_today_can_edit_nested_notes_and_reopen_them_without_touching_the_prose() {
    let fixture = tempfile::tempdir().unwrap();
    let library = fixture.path().join("Commonplace");
    let cache = fixture.path().join("cache");
    let mut desk = Desk::open(book("brain-today", true), 80, 24);
    desk.app
        .commonplace
        .set_paths(library.clone(), cache.clone());
    let first_scene_body = desk.app.editor.text();
    desk.key(KeyCode::Tab);
    desk.typed("Write draft stays here.");
    let prose = desk.app.editor.text();
    assert!(!library.exists());

    desk.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    assert!(desk.info().contains("Outline · Today"));
    desk.key(KeyCode::Char('n'));
    desk.typed("Research");
    desk.app.run_action(palette::Action::Undo);
    desk.draw();
    assert!(!desk.shows("Research"));
    assert_eq!(desk.app.editor.text(), prose);
    desk.app.run_action(palette::Action::Redo);
    desk.draw();
    assert!(desk.shows("Research"));
    desk.press(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::SUPER));
    assert!(desk.shows("No matching works"));
    desk.press(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::SUPER));
    assert!(desk.info().contains("Study · All cards"));
    assert!(desk.shows("No cards due"));
    desk.press(KeyEvent::new(
        KeyCode::Modifier(ModifierKeyCode::LeftSuper),
        KeyModifiers::NONE,
    ));
    assert!(matches!(
        desk.app.overlay,
        Overlay::Palette {
            under_bar: true,
            ..
        }
    ));
    desk.ctrl('z');
    assert_eq!(desk.app.editor.text(), prose);
    desk.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::SUPER));
    assert!(matches!(
        desk.app.overlay,
        Overlay::Palette {
            under_bar: true,
            ..
        }
    ));
    desk.key(KeyCode::Esc);
    desk.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::SUPER));
    assert!(!desk.shows("Research"));
    desk.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    assert!(desk.shows("Research"));
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Right);
    desk.key(KeyCode::Char('n'));
    dispatch_event(
        &mut desk.app,
        Event::Paste("A note from the library".into()),
        &mut desk.armed,
    );
    desk.ctrl('s');
    assert!(desk.shows("A note from the library"));
    desk.key(KeyCode::Left);
    assert!(desk.shows("Research"));
    assert!(!desk.shows("A note from the library"));

    desk.key(KeyCode::Char('n'));
    desk.typed("Discard this");
    desk.key(KeyCode::Esc);
    assert!(!desk.shows("Discard this"));
    assert_eq!(desk.app.editor.text(), prose);
    drop(desk);

    let mut desk = Desk::open(book("brain-reopen", true), 80, 24);
    desk.app.commonplace.set_paths(library, cache);
    desk.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    desk.key(KeyCode::Right);
    assert!(desk.shows("A note from the library"));
    assert_eq!(desk.app.editor.text(), first_scene_body);
}

#[test]
fn study_cards_use_a_saved_search_and_never_type_into_the_manuscript() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::model::{Builtin, NodeId, Place};
    use grimoire_brain::schema::SavedQuery;

    let fixture = tempfile::tempdir().unwrap();
    let library = fixture.path().join("Commonplace");
    let cache = fixture.path().join("cache");
    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let tag = NodeId::Builtin(Builtin::Concept);
    store
        .create_tagged_note(
            Place::default(),
            "Prompt for Review :: Answer for Review",
            Some(tag),
        )
        .unwrap();
    store
        .create_note_with_text(Place::default(), "Separate prompt :: Separate answer")
        .unwrap();
    let list = store
        .create_note_with_text(Place::default(), "Concept queue")
        .unwrap();
    store
        .set_search(list, Some(SavedQuery::Tagged(tag)))
        .unwrap();
    drop(store);

    let mut desk = Desk::open(book("review-cards", true), 80, 24);
    desk.app
        .commonplace
        .set_paths(library.clone(), cache.clone());
    desk.key(KeyCode::Tab);
    desk.typed("Manuscript draft");
    let draft = desk.app.editor.text();
    desk.press(KeyEvent::new(KeyCode::Char('4'), KeyModifiers::SUPER));
    assert!(desk.info().contains("2 due · Card 1 of 2"));
    desk.key(KeyCode::Char('f'));
    desk.typed("Concept queue");
    desk.key(KeyCode::Enter);
    assert!(desk.info().contains("Concept queue · 1 due · Card 1 of 1"));
    assert!(desk.info().contains("2 left today"));
    assert!(desk.shows("Prompt for Review"));
    assert!(!desk.shows("Answer for Review"));
    desk.key(KeyCode::Char('3'));
    assert!(desk.shows("Prompt for Review"));
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Answer for Review"));
    desk.key(KeyCode::Char('5'));
    assert!(desk.shows("No cards due"));
    assert!(desk.rows()[0].contains("S │"));
    desk.typed("Pasted over nothing");
    assert_eq!(desk.app.editor.text(), draft);
    drop(desk);
    let store = PagedBrain::open_library(&library, &cache).unwrap();
    let snapshot = store.project().unwrap();
    let events: Vec<_> = snapshot.review_events().collect();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].1.grade, 5);
}

#[cfg(target_os = "linux")]
#[test]
fn read_imports_an_epub_from_the_attachment_path_and_previews_its_rename() {
    use grimoire_core::export::{ExportOptions, Scope, export};

    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let project = book("epub-attach", true);
    // A long section, with the passage the test follows far from its start.
    let filler: String = (1..=60)
        .map(|n| format!("Filler paragraph number {n} of the long walk.\n\n"))
        .collect();
    fs::write(
        first_scene(&project),
        format!("{filler}The tide turned along the estuary bank."),
    )
    .unwrap();
    let mut desk = Desk::open(project, 80, 24);
    let generated = export(
        &desk.app.project,
        &ExportOptions {
            docx: false,
            pdf: false,
            epub: true,
            markdown: false,
            paperback: false,
            paperback_pdf: false,
            trim: None,
            parts: None,
            scope: Scope::Whole,
        },
    )
    .unwrap();
    let epub = generated
        .files
        .into_iter()
        .find(|path| path.extension().is_some_and(|ext| ext == "epub"))
        .unwrap();
    desk.app
        .commonplace
        .set_paths(library.clone(), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    desk.menu(&["Tools", "Notes", "read"]);
    assert_eq!(desk.app.help_context(), "read-an-epub");
    desk.key(KeyCode::Char('a'));
    assert!(desk.shows("ADD AN EPUB"));
    assert_eq!(desk.app.help_context(), "read-an-epub");
    desk.key(KeyCode::Esc);
    desk.typed("nAlong the Estuary");
    desk.key(KeyCode::Enter);
    desk.typed("eauthor = Rao, Mira");
    desk.key(KeyCode::Enter);
    for attempt in 0..2 {
        desk.key(KeyCode::Char('m'));
        desk.typed(epub.to_str().unwrap());
        desk.key(KeyCode::Enter);
        for _ in 0..3_000 {
            desk.app.tick_deck();
            desk.app.tick_import();
            desk.draw();
            if desk.shows("Attach to the selected edition") {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(desk.shows("Attach to the selected edition"));
        if attempt == 0 {
            let files = library.join("files");
            let aside = library.join("files-before-error");
            if files.is_dir() {
                fs::rename(&files, &aside).unwrap();
            }
            fs::write(&files, b"file in place of a directory").unwrap();
            desk.key(KeyCode::Enter);
            assert!(desk.shows("Attach to the selected edition"));
            assert!(!desk.app.msg.is_empty());
            fs::remove_file(&files).unwrap();
            if aside.is_dir() {
                fs::rename(aside, files).unwrap();
            }
        }
        desk.key(KeyCode::Enter);
    }
    let filed = library.join("Books/Rao_Mira/Along_the_Estuary.epub");
    assert!(filed.is_file());
    wait_for_epub_text(&mut desk, "Title Page");
    assert_eq!(desk.app.help_context(), "read-an-epub");
    desk.key(KeyCode::Char('t'));
    assert!(desk.shows("Contents"));
    desk.key(KeyCode::Esc);
    desk.ctrl('f');
    desk.typed("TIDE TURNED");
    // Undo and redo reach the search box.
    desk.ctrl('z');
    assert!(!desk.shows("TIDE TURNED"));
    desk.ctrl('y');
    assert!(desk.shows("TIDE TURNED"));
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "tide turned along");
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "The tide turned");
    assert!(!desk.shows("Filler paragraph number 1 "));
    // 80 and 120 columns both reach the 76-column cap. Narrow below it, so the
    // layout really reflows, and the passage must stay in view.
    desk.term.backend_mut().resize(40, 24);
    wait_for_epub_text(&mut desk, "The tide turned");
    assert!(!desk.shows("Filler paragraph number 1 "));
    desk.term.backend_mut().resize(120, 35);
    wait_for_epub_text(&mut desk, "The tide turned");
    desk.key(KeyCode::Char('B'));
    assert!(desk.shows("Add bookmark"));
    desk.key(KeyCode::Enter);
    desk.press(key_named("Super+1"));
    desk.press(key_named("Super+2"));
    assert!(desk.shows("The tide turned"));
    desk.key(KeyCode::Esc);
    desk.typed("etitle = Tidal Notes");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Books/Rao_Mira/Tidal_Notes.epub"));
    assert!(filed.is_file());
    let proposed = library.join("Books/Rao_Mira/Tidal_Notes.epub");
    fs::write(&proposed, b"another file").unwrap();
    desk.key(KeyCode::Enter);
    assert!(desk.app.msg.contains("path changed"));
    assert!(desk.shows("Books/Rao_Mira/Tidal_Notes.epub"));
    assert!(filed.is_file());
    fs::remove_file(&proposed).unwrap();
    desk.key(KeyCode::Enter);
    assert!(!filed.exists());
    assert!(library.join("Books/Rao_Mira/Tidal_Notes.epub").is_file());
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "The tide turned");
    desk.key(KeyCode::Char('b'));
    assert!(desk.shows("Bookmarks"));
    assert!(desk.shows("The tide turned"));
    desk.key(KeyCode::Char('e'));
    assert!(desk.shows("Rename bookmark"));
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Char('b'));
    desk.key(KeyCode::Delete);
    assert!(desk.shows("Remove bookmark?"));
    desk.key(KeyCode::Enter);
    assert!(!desk.shows("The tide turned"));
}

#[cfg(target_os = "linux")]
fn wait_for_epub_text(desk: &mut Desk, text: &str) {
    for _ in 0..3_000 {
        desk.app.tick_deck();
        desk.draw();
        if desk.shows(text) && !desk.shows("Opening EPUB…") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("did not see {text:?}: {:?}", desk.rows());
}

#[test]
fn read_adds_editions_and_edits_the_selected_record_without_rewriting_the_work() {
    let folder = tempfile::tempdir().unwrap();
    let library = folder.path().join("Commonplace");
    let cache = folder.path().join("cache");
    let mut desk = Desk::open(book("library-editions", true), 100, 28);
    desk.app
        .commonplace
        .set_paths(library.clone(), cache.clone());
    desk.menu(&["Tools", "Notes", "read"]);
    desk.key(KeyCode::Char('n'));
    desk.typed("The Garden Book");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("The Garden Book"));
    assert!(desk.info().contains("read · The Garden Book"));
    desk.key(KeyCode::Char('b'));
    desk.typed("Revised");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Revised"));
    desk.key(KeyCode::Char('e'));
    desk.typed("title = Gardens, revised");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Gardens, revised"));
    desk.key(KeyCode::Esc);
    assert!(desk.shows("The Garden Book"));
    assert!(!desk.shows("Gardens, revised"));
    assert!(desk.info().contains("1 work · All sources · Title"));
    desk.key(KeyCode::Char('f'));
    desk.typed("revised");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("The Garden Book"));
}

#[test]
fn edition_picker_links_an_outline_note_to_a_stable_work_and_edition() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::library::Edition;
    use grimoire_brain::model::{NodeId, Place};
    use serde_json::json;

    let fixture = tempfile::tempdir().unwrap();
    let library = fixture.path().join("Commonplace");
    let cache = fixture.path().join("cache");
    let edition = {
        let mut store = PagedBrain::open_library(&library, &cache).unwrap();
        let record = json!({"type":"book","title":"A History of Gardens"});
        store
            .create_work(
                Place::default(),
                Edition::new(record.as_object().unwrap().clone(), 1234),
            )
            .unwrap()
    };
    let mut desk = Desk::open(book("library-brain-link", true), 100, 28);
    desk.app
        .commonplace
        .set_paths(library.clone(), cache.clone());
    desk.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    desk.key(KeyCode::Char('n'));
    desk.typed("@Gardens");
    assert!(desk.shows("Link a Commonplace edition"));
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    assert!(desk.shows("A History of Gardens"));
    drop(desk);

    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let today = NodeId::Today(chrono::Local::now().date_naive());
    let row = store.children(Some(today), 0, 10).unwrap().remove(0);
    let marker = format!(
        "brain:{}#{}",
        edition.work.external_id(),
        NodeId::Note(edition.edition).external_id()
    );
    assert!(row.body.contains(&marker));
    assert_eq!(store.details(row.id).unwrap().links, [edition.work]);
}

fn catalogue_writer(
    tag: &str,
    fixture: crate::catalogue::fetch::FixtureFetch,
) -> (
    Desk,
    tempfile::TempDir,
    std::sync::Arc<crate::catalogue::fetch::FixtureFetch>,
) {
    let folder = tempfile::tempdir().unwrap();
    let mut desk = metric_writer(tag, 80, 24);
    desk.app.commonplace.set_paths(
        folder.path().join("Commonplace"),
        folder.path().join("cache"),
    );
    let fetch = std::sync::Arc::new(fixture);
    desk.app.catalogue_fetch = fetch.clone();
    (desk, folder, fetch)
}

fn poll_catalogue(desk: &mut Desk, mut ready: impl FnMut(&Desk) -> bool) {
    let start = Instant::now();
    while !ready(desk) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{:?}",
            desk.rows()
        );
        desk.app.tick_deck();
        desk.draw();
        std::thread::sleep(Duration::from_millis(5));
    }
}

const CRIME_QUERY: &str = "crime and punishment penguin";
const CRIME_SEARCH: &str = r#"{"docs":[{
    "key":"/works/OL166894W","title":"Преступление и наказание","edition_count":1178,
    "author_name":["Fyodor Dostoevsky"],
    "editions":{"docs":[{"key":"/books/OL1M","title":"Crime and Punishment",
        "publisher":["Penguin Books"],"publish_date":["August 30, 1998"],
        "isbn":["9780140621808","0140621806"]}]}
}]}"#;
const SOLITUDE_QUERY: &str = "one hundred years of solitude";
const SOLITUDE_TITLE: &str = "One Hundred Years of Solitude";
const SOLITUDE_LINE: &str = "García Márquez, Gabriel. One Hundred Years of Solitude.";
const CROSSREF_EMPTY: &str = r#"{"message":{"items":[]}}"#;

fn dispossessed_fixture() -> crate::catalogue::fetch::FixtureFetch {
    use crate::catalogue::{fetch::FixtureFetch, openlibrary};

    FixtureFetch::new()
        .reply(
            &openlibrary::search_url("dispossessed"),
            200,
            r#"{"docs":[{
                "key":"/works/OL3W","title":"The Dispossessed",
                "author_name":["Ursula K. Le Guin"],"author_key":["OL3A"],
                "editions":{"docs":[{"key":"/books/OL3M","title":"The Dispossessed",
                    "publisher":["Harper & Row"],"publish_date":["1974"]}]}
            }]}"#,
        )
        .reply("https://api.crossref.org/works?", 200, CROSSREF_EMPTY)
        .reply(
            "https://openlibrary.org/authors/OL3A.json",
            200,
            r#"{"personal_name":"Le Guin, Ursula K."}"#,
        )
}

#[test]
fn outline_at_links_a_catalogue_book_with_no_page_step() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::model::NodeId;

    let (mut desk, folder, _) = catalogue_writer("brain-at-catalogue", dispossessed_fixture());
    desk.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    desk.key(KeyCode::Char('n'));
    desk.typed("@dispossessed");
    assert!(desk.shows("Catalogue · online search on"));
    poll_catalogue(&mut desk, |desk| desk.shows("The Dispossessed"));
    desk.key(KeyCode::Enter);
    poll_catalogue(&mut desk, |desk| desk.app.overlay == Overlay::None);
    assert!(!desk.shows("Page ["));
    desk.key(KeyCode::Enter);
    drop(desk);

    let library = folder.path().join("Commonplace");
    let cache = folder.path().join("cache");
    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    let (edition, _) = store
        .find_editions("The Dispossessed", 1)
        .unwrap()
        .remove(0);
    let today = NodeId::Today(chrono::Local::now().date_naive());
    let row = store.children(Some(today), 0, 10).unwrap().remove(0);
    assert!(row.body.contains("[The Dispossessed](brain:"));
    assert_eq!(store.details(row.id).unwrap().links, [edition.work]);
}

#[test]
fn read_at_adds_a_catalogue_edition() {
    use grimoire_core::sources;

    let (mut desk, _folder, _) = catalogue_writer("library-at-catalogue", dispossessed_fixture());
    let draft = desk.app.editor.text();
    desk.menu(&["Tools", "Notes", "read"]);
    desk.typed("@dispossessed");
    assert!(desk.shows("Search Open Library and Crossref · ISBN, DOI, title or author"));
    poll_catalogue(&mut desk, |desk| desk.shows("The Dispossessed"));
    desk.key(KeyCode::Enter);
    poll_catalogue(&mut desk, |desk| desk.shows("read · The Dispossessed"));
    assert!(desk.shows("› Edition · The Dispossessed"));
    let store = desk.app.commonplace_store_if_present().unwrap().unwrap();
    let (_, edition) = store
        .find_editions("The Dispossessed", 1)
        .unwrap()
        .remove(0);
    assert_eq!(edition.bibliography["author"][0]["family"], "Le Guin");
    assert_eq!(desk.app.editor.text(), draft);
    let project = sources::Snapshot::open(&desk.root).unwrap();
    assert!(project.sources.iter().next().is_none());
}

#[test]
fn read_d_and_l_still_work_with_online_search_off() {
    use crate::catalogue::{crossref, fetch::FixtureFetch, openlibrary};

    let isbn_url = openlibrary::isbn_url("9780140328721");
    let doi_url = crossref::doi_url("10.2307/40149212");
    let fixture = FixtureFetch::new()
        .reply(
            &isbn_url,
            200,
            r#"{"ISBN:9780140328721":{"title":"Fantastic Mr. Fox",
                "works":[{"key":"/works/OL4W"}],
                "authors":[{"name":"Roald Dahl","key":"/authors/OL4A"}]}}"#,
        )
        .reply(
            &doi_url,
            200,
            r#"{"message":{"type":"journal-article","title":["Article"]}}"#,
        );
    let (mut desk, _folder, fetch) = catalogue_writer("library-exact-off", fixture);
    desk.app.catalogue_on = false;
    desk.menu(&["Tools", "Notes", "read"]);
    desk.key(KeyCode::Char('@'));
    assert!(desk.shows("Online search is off · Settings › Writing › Manuscript"));
    desk.typed("l978-0-14-032872-1");
    desk.app.tick_deck();
    assert!(fetch.requests().is_empty());
    desk.key(KeyCode::Enter);
    poll_catalogue(&mut desk, |desk| desk.shows("Fantastic Mr. Fox"));
    assert_eq!(fetch.requests().as_slice(), std::slice::from_ref(&isbn_url));
    desk.keys(&[KeyCode::Right, KeyCode::Enter]);
    assert!(desk.shows("read · Fantastic Mr. Fox"));
    assert_eq!(fetch.requests().as_slice(), std::slice::from_ref(&isbn_url));
    desk.key(KeyCode::Esc);

    desk.key(KeyCode::Char('d'));
    assert!(desk.shows("doi:"));
    dispatch_event(
        &mut desk.app,
        Event::Paste("https://doi.org/10.2307/40149212".into()),
        &mut desk.armed,
    );
    assert_eq!(fetch.requests().as_slice(), std::slice::from_ref(&isbn_url));
    desk.key(KeyCode::Enter);
    poll_catalogue(&mut desk, |desk| desk.shows("Article"));
    assert_eq!(fetch.requests(), [isbn_url, doi_url]);
}

fn solitude_fixture() -> crate::catalogue::fetch::FixtureFetch {
    use crate::catalogue::{fetch::FixtureFetch, openlibrary};

    FixtureFetch::new()
        .reply(
            &openlibrary::search_url(SOLITUDE_QUERY),
            200,
            r#"{"docs":[{
                "key":"/works/OL2W","title":"One Hundred Years of Solitude",
                "author_name":["Gabriel García Márquez"],"author_key":["OL2A"],
                "editions":{"docs":[{"key":"/books/OL2M","title":"One Hundred Years of Solitude",
                    "publisher":["Harper Perennial"],"publish_date":["2006"]}]}
            }]}"#,
        )
        .reply("https://api.crossref.org/works?", 200, CROSSREF_EMPTY)
        .reply(
            "https://openlibrary.org/authors/OL2A.json",
            200,
            r#"{"remote_ids":{"wikidata":"Q5878"}}"#,
        )
        .reply(
            "https://query.wikidata.org/sparql?",
            200,
            r#"{"results":{"bindings":[{"lc":{"value":"n78095302"}}]}}"#,
        )
        .reply_with_headers(
            "https://id.loc.gov/authorities/names/n78095302.json",
            200,
            &[("X-PrefLabel", "García Márquez, Gabriel, 1927-2014")],
            "",
        )
}

#[test]
fn typing_at_shows_catalogue_books_after_local_sources() {
    use crate::catalogue::{fetch::FixtureFetch, openlibrary};

    let fixture = FixtureFetch::new()
        .reply(&openlibrary::search_url(CRIME_QUERY), 200, CRIME_SEARCH)
        .reply("https://api.crossref.org/works?", 200, CROSSREF_EMPTY);
    let (mut desk, _folder, _) = catalogue_writer("catalogue-local-order", fixture);
    fs::write(
        desk.root.join("sources.json"),
        r#"[{"id":"dostoevsky-crime","type":"book","title":"Crime and Punishment Penguin 2003"}]"#,
    )
    .unwrap();
    desk.typed("@crime and punishment penguin");
    poll_catalogue(&mut desk, |desk| desk.shows("1178 editions →"));
    let rows = desk.rows();
    let project = rows.iter().position(|row| row.contains("dostoevsky-crime"));
    let catalogue = rows.iter().position(|row| row.contains("Catalogue"));
    assert!(project.unwrap() < catalogue.unwrap());
    assert!(rows.iter().any(|row| {
        row.contains("Crime and Punishment")
            && row.contains("Penguin Books 1998")
            && row.contains("1178 editions →")
    }));
}

/// MLA 9 lists pages that aren't consecutive with commas: (Dostoevsky 54, 56).
#[test]
fn a_citation_can_name_pages_that_are_not_consecutive() {
    use crate::catalogue::{fetch::FixtureFetch, openlibrary};

    let fixture = FixtureFetch::new()
        .reply(&openlibrary::search_url(CRIME_QUERY), 200, CRIME_SEARCH)
        .reply("https://api.crossref.org/works?", 200, CROSSREF_EMPTY);
    let (mut desk, _folder, _) = catalogue_writer("cite-two-pages", fixture);
    fs::write(
        desk.root.join("sources.json"),
        r#"[{"id":"dostoevsky-crime","type":"book","title":"Crime and Punishment Penguin 2003"}]"#,
    )
    .unwrap();
    desk.typed("@crime and punishment penguin");
    poll_catalogue(&mut desk, |desk| desk.shows("dostoevsky-crime"));
    desk.key(KeyCode::Enter);
    desk.typed("54, 56");
    desk.key(KeyCode::Enter);
    assert!(!desk.shows("Enter a page"), "{}", desk.rows().join("\n"));
    assert_eq!(desk.app.editor.text(), "[@dostoevsky-crime, pp. 54, 56]");
}

#[test]
fn picking_a_catalogue_book_shows_its_works_cited_line_then_cites_with_a_page() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_core::sources;

    let (mut desk, folder, fetch) = catalogue_writer("catalogue-page", solitude_fixture());
    let library = folder.path().join("Commonplace");
    let cache = folder.path().join("cache");
    drop(PagedBrain::open_library(&library, &cache).unwrap());
    desk.typed("@one hundred years of solitude");
    poll_catalogue(&mut desk, |desk| desk.shows(SOLITUDE_TITLE));
    desk.key(KeyCode::Enter);
    poll_catalogue(&mut desk, |desk| desk.shows(SOLITUDE_LINE));
    assert!(
        fetch
            .requests()
            .iter()
            .any(|url| url.contains("id.loc.gov"))
    );
    desk.typed("194");
    desk.key(KeyCode::Enter);
    let project = sources::Snapshot::open(&desk.root).unwrap();
    let (key, record) = project.sources.iter().next().unwrap();
    assert!(key.starts_with("library-"));
    assert_eq!(desk.app.editor.text(), format!("[@{key}, p. 194]"));
    assert_eq!(record["title"], SOLITUDE_TITLE);
    assert_eq!(record["author"][0]["family"], "García Márquez");
    let link = sources::library_provenance(record).unwrap();
    let store = desk.app.commonplace_store_if_present().unwrap().unwrap();
    let (edition, metadata) = store.find_editions(SOLITUDE_TITLE, 1).unwrap().remove(0);
    assert_eq!(link.identity.work_id, edition.work.external_id());
    assert_eq!(metadata.bibliography["author"], record["author"]);
}

#[test]
fn the_editions_list_scrolls_and_loads_more() {
    use crate::catalogue::{fetch::FixtureFetch, openlibrary};

    let first_url = openlibrary::editions_url("OL166894W", 0);
    let next_url = openlibrary::editions_url("OL166894W", 50);
    let fixture = FixtureFetch::new()
        .reply(&openlibrary::search_url(CRIME_QUERY), 200, CRIME_SEARCH)
        .reply("https://api.crossref.org/works?", 200, CROSSREF_EMPTY)
        .reply(
            &first_url,
            200,
            r#"{"entries":[
                {"title":"Schuld und Sühne","languages":[{"key":"/languages/ger"}]},
                {"title":"Crime and Punishment","languages":[{"key":"/languages/eng"}],
                    "publishers":["Penguin Books"],"publish_date":"1998"},
                {"title":"Crime e Castigo","languages":[{"key":"/languages/por"}]}
            ],"links":{"next":"/works/OL166894W/editions.json?limit=50&offset=50"}}"#,
        )
        .reply(
            &next_url,
            200,
            r#"{"entries":[{"title":"Crime and Punishment","publishers":["Vintage"],
                "publish_date":"1993"}]}"#,
        );
    let (mut desk, _folder, fetch) = catalogue_writer("catalogue-editions", fixture);
    desk.typed("@crime and punishment penguin");
    poll_catalogue(&mut desk, |desk| desk.shows("1178 editions →"));
    desk.key(KeyCode::Right);
    poll_catalogue(&mut desk, |desk| desk.shows("Crime e Castigo"));
    let rows = desk.rows();
    let english = rows
        .iter()
        .position(|row| row.contains("Penguin Books 1998"));
    let german = rows.iter().position(|row| row.contains("Schuld und Sühne"));
    assert!(english.unwrap() < german.unwrap());
    assert!(fetch.requests().contains(&first_url));
    assert!(!fetch.requests().contains(&next_url));
    desk.keys(&[KeyCode::Down, KeyCode::Down]);
    poll_catalogue(&mut desk, |desk| desk.shows("Vintage 1993"));
    assert!(fetch.requests().contains(&next_url));
    desk.key(KeyCode::Left);
    assert!(desk.shows("1178 editions →"));
}

#[test]
fn a_catalogue_pick_without_commonplace_still_cites() {
    use grimoire_core::sources;

    let (mut desk, folder, _) = catalogue_writer("catalogue-no-library", solitude_fixture());
    desk.typed("@one hundred years of solitude");
    poll_catalogue(&mut desk, |desk| desk.shows(SOLITUDE_TITLE));
    desk.key(KeyCode::Enter);
    poll_catalogue(&mut desk, |desk| desk.shows(SOLITUDE_LINE));
    desk.key(KeyCode::Char('e'));
    assert!(desk.shows("Edit source"));
    desk.keys(&[KeyCode::Tab; 7]);
    desk.typed(" Classics");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Page []"));
    let pending = sources::Snapshot::open(&desk.root).unwrap();
    assert!(pending.sources.iter().next().is_none());
    desk.key(KeyCode::Enter);
    let project = sources::Snapshot::open(&desk.root).unwrap();
    let (key, record) = project.sources.iter().next().unwrap();
    assert_eq!(key, "garciamarquez2006");
    assert_eq!(record["title"], SOLITUDE_TITLE);
    assert_eq!(record["publisher"], "Harper Perennial Classics");
    assert_eq!(desk.app.editor.text(), format!("[@{key}]"));
    assert!(!folder.path().join("Commonplace").exists());
}

#[test]
fn a_catalogue_pick_after_the_text_changed_is_refused() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_core::sources;

    let (mut desk, folder, _) = catalogue_writer("catalogue-changed-text", solitude_fixture());
    let library = folder.path().join("Commonplace");
    let cache = folder.path().join("cache");
    drop(PagedBrain::open_library(&library, &cache).unwrap());
    desk.typed("@one hundred years of solitude");
    poll_catalogue(&mut desk, |desk| desk.shows(SOLITUDE_TITLE));
    desk.app.editor.set_text("The manuscript changed.");
    desk.key(KeyCode::Enter);
    poll_catalogue(&mut desk, |desk| {
        desk.shows("The writing cursor or text changed. Open the picker again.")
    });
    assert_eq!(desk.app.editor.text(), "The manuscript changed.");
    let project = sources::Snapshot::open(&desk.root).unwrap();
    assert!(project.sources.iter().next().is_none());
    let store = desk.app.commonplace_store_if_present().unwrap().unwrap();
    assert_eq!(store.find_editions(SOLITUDE_TITLE, 1).unwrap().len(), 1);
}

#[test]
fn with_catalogue_search_off_at_is_local_only() {
    use crate::catalogue::fetch::FixtureFetch;

    let (mut desk, _folder, fetch) = catalogue_writer("catalogue-off", FixtureFetch::new());
    fs::write(
        desk.root.join("sources.json"),
        r#"[{"id":"dune","type":"book","title":"Dune"}]"#,
    )
    .unwrap();
    desk.app.catalogue_on = false;
    desk.typed("@not here");
    desk.key(KeyCode::Enter);
    desk.app.tick_deck();
    desk.draw();
    assert!(desk.shows("online search off"));
    assert!(fetch.requests().is_empty());
    desk.key(KeyCode::Esc);
    desk.typed("@dune");
    desk.keys(&[KeyCode::Enter, KeyCode::Enter]);
    assert_eq!(desk.app.editor.text(), "[@dune]");
    assert!(fetch.requests().is_empty());
}

#[test]
fn offline_shows_one_quiet_line() {
    use crate::catalogue::fetch::FixtureFetch;

    let (mut desk, _folder, fetch) = catalogue_writer("catalogue-offline", FixtureFetch::new());
    desk.typed("@dune");
    poll_catalogue(&mut desk, |desk| {
        desk.shows("Offline: showing local sources")
    });
    let screen = desk.rows().join("\n");
    assert_eq!(screen.matches("Offline: showing local sources").count(), 1);
    assert_eq!(fetch.requests().len(), 2);
}

#[test]
fn add_a_source_fills_from_a_search_and_saves_the_corrected_version() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_core::sources;

    let (mut desk, folder, _) = catalogue_writer("catalogue-corrected-source", solitude_fixture());
    let library = folder.path().join("Commonplace");
    let cache = folder.path().join("cache");
    drop(PagedBrain::open_library(&library, &cache).unwrap());
    desk.app.run_action(palette::Action::AddProjectSource);
    desk.typed(SOLITUDE_QUERY);
    poll_catalogue(&mut desk, |desk| desk.shows(SOLITUDE_TITLE));
    desk.key(KeyCode::Enter);
    poll_catalogue(&mut desk, |desk| desk.shows("Publisher [Harper Perennial]"));
    assert!(desk.shows("Authors (Family, Given; …) [García Márquez, Gabriel]"));
    assert!(
        desk.app
            .commonplace_store_if_present()
            .unwrap()
            .unwrap()
            .find_editions(SOLITUDE_TITLE, 1)
            .unwrap()
            .is_empty()
    );

    desk.keys(&[KeyCode::Tab; 7]);
    desk.typed(" Classics");
    desk.key(KeyCode::Enter);

    let project = sources::Snapshot::open(&desk.root).unwrap();
    let (_, record) = project.sources.iter().next().unwrap();
    assert_eq!(record["publisher"], "Harper Perennial Classics");
    let link = sources::library_provenance(record).unwrap();
    let store = desk.app.commonplace_store_if_present().unwrap().unwrap();
    let (edition, metadata) = store.find_editions(SOLITUDE_TITLE, 1).unwrap().remove(0);
    assert_eq!(link.identity.work_id, edition.work.external_id());
    assert_eq!(
        link.identity.edition_id,
        grimoire_brain::model::NodeId::Note(edition.edition).external_id()
    );
    assert_eq!(
        metadata.bibliography["publisher"],
        "Harper Perennial Classics"
    );
    assert!(!desk.app.review_library_changes(false));
}

#[test]
fn a_conference_paper_keeps_its_type() {
    use crate::catalogue::{crossref, fetch::FixtureFetch, openlibrary};
    use grimoire_core::sources;

    let query = "catalogue studies";
    let fixture = FixtureFetch::new()
        .reply(&openlibrary::search_url(query), 200, r#"{"docs":[]}"#)
        .reply(
            &crossref::search_url(query),
            200,
            r#"{"message":{"items":[
                {"type":"proceedings-article","title":["Searching Catalogues"]},
                {"type":"reference-entry","title":["Catalogue Indexes"]}
            ]}}"#,
        );
    let (mut desk, folder, _) = catalogue_writer("catalogue-form-types", fixture);
    for (title, label) in [
        ("Searching Catalogues", "Type [Conference paper]"),
        ("Catalogue Indexes", "Type [entry-encyclopedia]"),
    ] {
        desk.app.run_action(palette::Action::AddProjectSource);
        desk.typed(query);
        poll_catalogue(&mut desk, |desk| desk.shows("Catalogue Indexes"));
        if title == "Catalogue Indexes" {
            desk.key(KeyCode::Down);
        }
        desk.key(KeyCode::Enter);
        assert!(desk.shows(label));
        assert!(desk.shows(&format!("Title [{title}]")));
        desk.key(KeyCode::Enter);
    }

    let project = sources::Snapshot::open(&desk.root).unwrap();
    assert_eq!(
        project.sources.get("searchingcatalogues").unwrap()["type"],
        "paper-conference"
    );
    assert_eq!(
        project.sources.get("catalogueindexes").unwrap()["type"],
        "entry-encyclopedia"
    );
    assert!(!folder.path().join("Commonplace").exists());
}

#[test]
fn the_form_shows_translator_isbn_place_and_accessed() {
    use crate::catalogue::fetch::FixtureFetch;
    use grimoire_core::sources;
    use serde_json::json;

    let (mut desk, _folder, fetch) = catalogue_writer("catalogue-form-fields", FixtureFetch::new());
    desk.app.run_action(palette::Action::AddProjectSource);
    desk.draw();
    for label in ["Translator", "ISBN []", "Place []", "Accessed"] {
        assert!(desk.shows(label), "missing {label}");
    }
    desk.keys(&[KeyCode::Tab; 3]);
    desk.typed("Crime and Punishment");
    desk.keys(&[KeyCode::BackTab; 4]);
    desk.typed("2026-11-24");
    desk.key(KeyCode::BackTab);
    desk.typed("9780140621808");
    desk.key(KeyCode::BackTab);
    desk.typed("London");
    desk.key(KeyCode::BackTab);
    desk.typed("Pevear, Richard; Volokhonsky, Larissa");
    desk.key(KeyCode::Enter);

    let project = sources::Snapshot::open(&desk.root).unwrap();
    let (_, record) = project.sources.iter().next().unwrap();
    assert_eq!(
        record["translator"],
        json!([
            {"family": "Pevear", "given": "Richard"},
            {"family": "Volokhonsky", "given": "Larissa"}
        ])
    );
    assert_eq!(record["ISBN"], "9780140621808");
    assert_eq!(record["publisher-place"], "London");
    assert_eq!(record["accessed"], json!({"date-parts": [[2026, 11, 24]]}));

    desk.app.run_action(palette::Action::ProjectSources);
    desk.key(KeyCode::Enter);
    for value in [
        "[Pevear, Richard; Volokhonsky",
        "ISBN [9780140621808]",
        "Place [London]",
        "[2026-11-24]",
    ] {
        assert!(desk.shows(value), "missing {value}");
    }
    assert!(fetch.requests().is_empty());
}

#[test]
fn view_menu_no_longer_lists_views() {
    use crate::app::outline::DeskView;
    use crate::palette::{Action, Title};

    for (width, height) in [(80, 24), (100, 30), (120, 40), (170, 48)] {
        let fixture = tempfile::tempdir().unwrap();
        let mut desk = Desk::open(
            book(&format!("rc28-desk-navigation-{width}"), true),
            width,
            height,
        );
        desk.app.commonplace.set_paths(
            fixture.path().join("Commonplace"),
            fixture.path().join("cache"),
        );
        for current in DeskView::ALL {
            desk.app.switch_desk_view(current);
            assert!(
                desk.app
                    .bar_rows(Title::View)
                    .iter()
                    .all(|row| !matches!(row.action, Action::SwitchDeskView(_)))
            );
        }
        let entries = palette::entries(&desk.app);
        for (view, key) in [
            (DeskView::Write, "Super+1"),
            (DeskView::Read, "Super+2"),
            (DeskView::Outline, "Super+3"),
            (DeskView::Study, "Super+4"),
        ] {
            assert!(
                entries
                    .iter()
                    .any(|entry| entry.action == Action::SwitchDeskView(view) && entry.key == key)
            );
        }
    }
}

#[test]
fn clicking_a_tile_switches_view() {
    use crate::app::outline::DeskView;
    use crate::palette::Title;

    let fixture = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("tile-click", true), 80, 24);
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );

    desk.app.on_click(79, 0);
    assert!(matches!(
        desk.app.overlay,
        Overlay::Bar {
            title: Title::Power,
            open: true,
            ..
        }
    ));
    desk.draw();
    desk.app.on_click(6, 0);
    assert_eq!(desk.app.desk_view, DeskView::Outline);
    assert_eq!(desk.app.overlay, Overlay::None);
    desk.draw();
    assert!(desk.info().contains("Outline · Today"));
}

#[test]
fn keyboard_reaches_tiles_and_power() {
    use crate::app::outline::DeskView;
    use crate::palette::{Action, Title};

    let fixture = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("tile-keys", true), 170, 48);
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.keys(&[KeyCode::F(10), KeyCode::Left]);
    assert!(matches!(
        desk.app.overlay,
        Overlay::Bar {
            tile: Some(DeskView::Write),
            open: false,
            ..
        }
    ));
    desk.keys(&[
        KeyCode::Right,
        KeyCode::Right,
        KeyCode::Left,
        KeyCode::Enter,
    ]);
    assert_eq!(desk.app.desk_view, DeskView::Read);
    assert_eq!(desk.app.overlay, Overlay::None);

    desk.key(KeyCode::F(10));
    desk.keys(&[KeyCode::Right; 6]);
    assert!(matches!(
        desk.app.overlay,
        Overlay::Bar {
            title: Title::Help,
            open: false,
            ..
        }
    ));
    desk.key(KeyCode::Right);
    assert!(matches!(
        desk.app.overlay,
        Overlay::Bar {
            title: Title::Power,
            open: true,
            ..
        }
    ));
    assert!(desk.shows("Lock"));
    assert_eq!(desk.app.bar_highlight().unwrap().action, Action::Lock);
}

#[test]
fn about_is_in_help() {
    use crate::palette::{Action, Title};

    let mut desk = Desk::open(book("about-in-help", true), 170, 48);
    let help = desk.app.bar_rows(Title::Help);
    let about = help.last().unwrap();
    assert_eq!(about.label, "About WrOS");
    assert_eq!(about.action, Action::About);
    assert!(
        desk.app
            .bar_rows(Title::Power)
            .iter()
            .all(|row| row.action != Action::About)
    );
    desk.menu(&["Help", "About WrOS"]);
    assert_eq!(desk.app.overlay, Overlay::About);
}

#[test]
fn rc28_outline_commands_explain_their_scope_and_cannot_move_hidden_scenes() {
    use crate::app::outline::DeskView;
    use crate::palette::{Action, Title};

    let fixture = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("rc28-outline-command-scope", true), 80, 24);
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    let scene = first_scene(&desk.root);
    let before = fs::read_to_string(&scene).unwrap();
    for view in [DeskView::Read, DeskView::Outline, DeskView::Study] {
        desk.app.switch_desk_view(view);
        desk.menu(&["Project", "Move down"]);
        assert!(
            desk.menu_open(),
            "an unavailable action should keep its menu open"
        );
        assert!(desk.status().contains("Switch to Write"));
        desk.key(KeyCode::Esc);
        assert!(desk.app.bar_rows(Title::Edit).iter().any(|row| {
            row.action == Action::Undo && row.dim == Some("Open a note or text field first.")
        }));
        assert!(desk.app.bar_rows(Title::Book).iter().any(|row| {
            row.action == Action::NewScene && row.key.is_empty() && row.dim.is_none()
        }));
        let palette = palette::entries(&desk.app);
        for action in [Action::Rename, Action::Delete, Action::MoveDown] {
            assert!(!palette.iter().any(|entry| entry.action == action));
            desk.app.run_action(action);
            assert_eq!(desk.app.overlay, Overlay::None);
            assert!(desk.app.msg.contains("Switch to Write"));
        }
        assert_eq!(desk.app.desk_view, view);
        assert_eq!(fs::read_to_string(&scene).unwrap(), before);
    }
    desk.app.switch_desk_view(DeskView::Write);
    assert!(
        desk.app
            .bar_rows(Title::Book)
            .iter()
            .any(|row| { row.action == Action::MoveDown && row.dim.is_none() })
    );
}

#[test]
fn rc28_project_search_from_read_opens_the_result_in_write() {
    use crate::app::outline::DeskView;

    let fixture = tempfile::tempdir().unwrap();
    let root = book("rc28-project-search-context", true);
    fs::write(
        first_scene(&root),
        "The observatory has a brass telescope.\n",
    )
    .unwrap();
    let mut desk = Desk::open(root, 80, 24);
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.app.switch_desk_view(DeskView::Read);
    desk.app.run_action(palette::Action::FindInBook);
    desk.typed("telescope");
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.desk_view, DeskView::Write);
    assert_eq!(
        desk.app.editor.selected_text().as_deref(),
        Some("telescope")
    );
    assert!(desk.shows("The observatory"));
}

#[test]
fn rc28_read_keeps_a_tag_filter_when_reopened_and_undoes_prompt_edits() {
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::library::Edition;
    use grimoire_brain::model::{Builtin, NodeId, Place};
    use serde_json::json;

    let fixture = tempfile::tempdir().unwrap();
    let library = fixture.path().join("Commonplace");
    let cache = fixture.path().join("cache");
    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    for title in ["Saffron Gardens", "Bridge Atlas"] {
        let data = json!({"type":"book", "title":title});
        let work = store
            .create_work(
                Place::default(),
                Edition::new(data.as_object().unwrap().clone(), 1234),
            )
            .unwrap();
        if title == "Saffron Gardens" {
            store
                .set_tag(work.work, NodeId::Builtin(Builtin::Concept), true)
                .unwrap();
        }
    }
    drop(store);
    let mut desk = Desk::open(book("rc28-library-filter", true), 80, 24);
    desk.app.commonplace.set_paths(library, cache);
    desk.press(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::SUPER));
    desk.typed("f#concept");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Saffron Gardens"));
    assert!(!desk.shows("Bridge Atlas"));
    desk.key(KeyCode::Char('f'));
    assert!(desk.shows("#concept"));
    desk.key(KeyCode::End);
    desk.key(KeyCode::Char('x'));
    desk.ctrl('z');
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Saffron Gardens"));
    assert!(!desk.shows("Bridge Atlas"));
    assert!(desk.shows("Filter: #concept"));
}

#[test]
fn named_outline_pages_are_reachable_from_today_and_exclude_day_pages() {
    let fixture = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("brain-pages", true), 80, 24);
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    assert!(desk.rows()[0].starts_with(" W r O S │"));
    desk.key(KeyCode::Char('p'));
    assert!(desk.shows("Outline · Pages"));
    assert!(desk.shows("No pages yet"));
    desk.key(KeyCode::Char('n'));
    desk.typed("Reading list");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("› • Reading list"));
    desk.key(KeyCode::Right);
    desk.key(KeyCode::Char('n'));
    desk.typed("A history of maps");
    desk.key(KeyCode::Enter);
    assert!(desk.shows("A history of maps"));
    desk.key(KeyCode::Char('t'));
    assert!(desk.shows("Outline · Today"));
    assert!(!desk.shows("Reading list"));
    desk.key(KeyCode::Char('p'));
    assert!(desk.shows("Reading list"));
    desk.key(KeyCode::Right);
    assert!(desk.shows("A history of maps"));
}

#[test]
fn outline_beside_write_saves_tagged_notes_and_keeps_the_manuscript_draft() {
    let fixture = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("brain-beside", true), 80, 24);
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.key(KeyCode::Tab);
    desk.typed("The manuscript retains its own draft.");
    let prose = desk.app.editor.text();
    desk.menu(&["View", "Outline beside Write"]);
    assert!(desk.shows("Outline · Project notes"));
    desk.key(KeyCode::Char('n'));
    desk.typed("Research for this project");
    desk.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    assert!(desk.shows("Outline · Today"));
    desk.press(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::SUPER));
    assert!(desk.shows("Research for this project"));
    let side = desk.app.commonplace.side_area;
    desk.app.on_click(side.x + 1, side.y);
    desk.key(KeyCode::Enter);
    assert!(desk.shows("Research for this project"));
    assert_eq!(desk.app.editor.text(), prose);
    let meta = Project::load(&desk.root).unwrap().meta;
    let tag = meta.outline_tag.expect("Project tag stored on disk");
    assert!(tag.parse::<grimoire_brain::model::NodeId>().is_ok());
}

#[test]
fn outline_links_backlinks_tags_and_saved_lists_are_editable_from_the_keyboard() {
    let fixture = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("brain-commands", true), 100, 30);
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.press(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::SUPER));
    for title in ["City maps", "Reading list"] {
        desk.key(KeyCode::Char('n'));
        desk.typed(title);
        desk.key(KeyCode::Enter);
    }
    for (key, argument) in [
        ('@', "City maps"),
        ('#', "book"),
        ('f', "Year=2026"),
        ('s', "#book"),
    ] {
        desk.key(KeyCode::Char(key));
        desk.typed(argument);
        desk.key(KeyCode::Enter);
    }
    assert!(desk.shows("Search results"));
    desk.key(KeyCode::Left);
    desk.key(KeyCode::Char('i'));
    assert!(desk.shows("#book"));
    assert!(desk.shows("→ City maps"));
    assert!(desk.shows("2026"));
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Up);
    desk.key(KeyCode::Char('b'));
    assert!(desk.shows("Backlinks"));
    assert!(desk.shows("Reading list"));
    desk.keys(&[KeyCode::Left, KeyCode::Right]);
    assert!(desk.info().contains("› City maps · 1 backlink"));
}

#[cfg(target_os = "linux")]
#[test]
fn every_ordered_desk_pair_renders_both_compact_tiles_in_both_orientations() {
    use crate::app::outline::DeskView;
    use crate::app::pair::Orientation;
    let fixture = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("paired-tile-renders", true), 80, 24);
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    for first in DeskView::ALL {
        for second in DeskView::ALL.into_iter().filter(|view| *view != first) {
            for orientation in [Orientation::Horizontal, Orientation::Vertical] {
                for (view, grip) in [(first, Some(orientation)), (second, None)] {
                    desk.app.prepare_paired_view(view).unwrap();
                    desk.app.activate_paired_view(view);
                    let mut term = Terminal::new(TestBackend::new(34, 10)).unwrap();
                    term.draw(|frame| {
                        ui::draw_desk_tile(frame, &mut desk.app, None, grip, true, false)
                    })
                    .unwrap();
                    let buffer = term.backend().buffer();
                    let cells = &buffer.content;
                    assert!(cells.iter().any(|cell| cell.symbol() != " "));
                    match grip {
                        Some(Orientation::Horizontal) => {
                            assert!((0..10).all(|y| buffer[(33, y)].symbol() == "│"));
                        }
                        Some(Orientation::Vertical) => {
                            assert!((0..34).all(|x| buffer[(x, 9)].symbol() == "─"));
                        }
                        None => {}
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn closing_the_focused_view_of_two_shows_the_one_that_stays() {
    use crate::app::outline::DeskView;
    use crate::app::pair::Command;

    let mut desk = Desk::open(book("paired-close-survivor", true), 120, 35);
    let fixture = tempfile::tempdir().unwrap();
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.app.pair.available = true;
    desk.app.pair_command(Command::PairWith(DeskView::Outline));
    desk.press(KeyEvent::new(
        KeyCode::Right,
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(desk.app.desk_view, DeskView::Outline);
    desk.app.pair_command(Command::Close);
    assert_eq!(desk.app.desk_view, DeskView::Write);
}

#[cfg(target_os = "linux")]
#[test]
fn ctrl_k_in_the_read_view_opens_the_palette_and_opens_a_third_view() {
    use crate::app::outline::DeskView;
    use crate::app::pair::Command;

    let mut desk = Desk::open(book("paired-read-palette", true), 120, 35);
    let fixture = tempfile::tempdir().unwrap();
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.app.pair.available = true;
    desk.app.pair_command(Command::OpenBeside(DeskView::Read));
    // Move to read the way the writer does, with Ctrl+Alt+Right.
    desk.press(KeyEvent::new(
        KeyCode::Right,
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(desk.app.desk_view, DeskView::Read);
    desk.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
    assert!(
        matches!(desk.app.overlay, Overlay::Palette { .. }),
        "Ctrl-K in read opened {:?}",
        desk.app.overlay
    );
    for c in "Open Outline below".chars() {
        desk.key(KeyCode::Char(c));
    }
    desk.key(KeyCode::Enter);
    let layout = desk.app.pair.saved.as_ref().unwrap();
    assert_eq!(
        layout.views(),
        vec![DeskView::Write, DeskView::Read, DeskView::Outline],
        "msg: {}",
        desk.app.msg
    );
}

#[test]
fn pair_shortcuts_route_through_the_app_without_taking_over_view_keys() {
    use crate::app::outline::DeskView;
    use crate::app::pair::{Command, Mode, Orientation};

    let mut desk = Desk::open(book("paired-key-routing", true), 120, 35);
    let fixture = tempfile::tempdir().unwrap();
    desk.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    desk.app.pair.available = true;
    desk.app.pair_command(Command::PairWith(DeskView::Outline));
    let ctrl_alt = KeyModifiers::CONTROL | KeyModifiers::ALT;
    let ctrl_alt_shift = ctrl_alt | KeyModifiers::SHIFT;
    // Ctrl+Alt+Arrows move focus directionally.
    desk.press(KeyEvent::new(KeyCode::Right, ctrl_alt));
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().focus,
        DeskView::Outline
    );
    desk.press(KeyEvent::new(KeyCode::Left, ctrl_alt));
    assert_eq!(desk.app.pair.saved.as_ref().unwrap().focus, DeskView::Write);
    // Ctrl+Alt+Shift+Arrows move the divider.
    desk.press(KeyEvent::new(KeyCode::Right, ctrl_alt_shift));
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().pair_ratio(),
        Some(550)
    );
    // Ctrl+Alt+E equalises.
    desk.press(KeyEvent::new(KeyCode::Char('e'), ctrl_alt));
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().pair_ratio(),
        Some(500)
    );
    // Ctrl+Alt+S swaps views.
    desk.press(KeyEvent::new(KeyCode::Char('s'), ctrl_alt));
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().views(),
        vec![DeskView::Outline, DeskView::Write]
    );
    desk.app.pair_command(Command::Split(Orientation::Vertical));
    desk.press(KeyEvent::new(KeyCode::Down, ctrl_alt_shift));
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().pair_ratio(),
        Some(550)
    );
    desk.press(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert_eq!(desk.app.pair.mode, Mode::Focus);
    desk.press(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    assert_eq!(desk.app.pair.mode, Mode::Pair);
}

#[cfg(target_os = "linux")]
#[test]
fn narrow_desk_tile_draws_too_narrow_notice_instead_of_breaking() {
    let mut desk = Desk::open(book("narrow-tile", true), 80, 24);
    let mut term = Terminal::new(TestBackend::new(30, 10)).unwrap();
    term.draw(|frame| ui::draw_desk_tile(frame, &mut desk.app, None, None, true, false))
        .unwrap();
    let text: String = term
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        text.contains("Too narrow"),
        "expected narrow notice, got: {text}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn adding_an_epub_waits_for_an_open_outline_edit_in_a_pair() {
    use crate::app::{outline::DeskView, pair::Command};
    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("paired-outline-import", true), 120, 35);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app.pair.available = true;
    desk.app.pair_command(Command::PairWith(DeskView::Outline));
    desk.app.switch_desk_view(DeskView::Outline);
    desk.typed("nAn unfinished note");
    assert!(desk.app.pair_modal());
    desk.app.run_action(crate::palette::Action::AddEpub);
    assert_eq!(desk.app.desk_view, DeskView::Outline);
    assert_eq!(desk.app.overlay, Overlay::None);
    assert!(desk.app.msg.contains("Finish the open edit"));
}

#[cfg(target_os = "linux")]
#[test]
fn failed_study_open_keeps_the_current_pair() {
    use crate::app::{
        outline::DeskView,
        pair::{Command, Mode},
    };
    let data = tempfile::tempdir().unwrap();
    let blocked = data.path().join("blocked");
    fs::write(&blocked, "file in place of a directory").unwrap();
    let mut desk = Desk::open(book("paired-study-failure", true), 120, 35);
    desk.app
        .commonplace
        .set_paths(blocked, data.path().join("cache"));
    desk.app.pair.available = true;
    desk.app
        .pair
        .command(Command::PairWith(DeskView::Read), DeskView::Write);
    desk.app.switch_desk_view(DeskView::Study);
    assert_eq!(desk.app.desk_view, DeskView::Write);
    assert_eq!(desk.app.pair.mode, Mode::Pair);
    assert!(desk.app.msg.contains("Could not open Study"));
}

#[cfg(target_os = "linux")]
#[test]
fn expanding_paired_write_completes_focus_practice_and_centres_the_cursor() {
    use crate::app::{
        outline::DeskView,
        pair::{Command, Mode},
    };
    use grimoire_core::editor::VisRow;
    let data = tempfile::tempdir().unwrap();
    let demo = data.path().join("Tutorial");
    grimoire_core::tutorial::create_demo(&demo).unwrap();
    let mut desk = Desk::open(demo, 120, 35);
    desk.key(KeyCode::Tab);
    desk.app.deck.progress.start(8).unwrap();
    desk.app.pair.available = true;
    desk.app
        .pair
        .command(Command::PairWith(DeskView::Read), DeskView::Write);
    desk.app.toggle_focus_mode();
    assert_eq!(desk.app.pair.mode, Mode::Focus);
    assert!(desk.app.deck.progress.completed.contains(&8));

    let prose = vec!["A line"; 40].join("\n");
    desk.app.editor = grimoire_core::editor::Editor::from_text(&prose);
    desk.app.editor.cy = 25;
    desk.app.edit_height = 10;
    desk.app.typewriter = true;
    let rows: Vec<_> = (0..40)
        .map(|line| VisRow {
            line,
            start: 0,
            end: 6,
            pad: 0,
            lower: 0,
        })
        .collect();
    desk.app.follow_caret(&rows);
    assert_eq!(desk.app.editor.scroll, 20);
}

impl Desk {
    fn open(root: PathBuf, w: u16, h: u16) -> Desk {
        let setup = Setup {
            music: music::Config::default(),
            theme: theme::default_theme(),
            settings: Settings::default(),
            background: false,
        };
        let mut app = App::with(Project::load(&root).unwrap(), setup).unwrap();
        isolate_desk_storage(&mut app, &root);
        let mut d = Desk {
            app,
            term: Terminal::new(TestBackend::new(w, h)).unwrap(),
            armed: false,
            left: false,
            root,
        };
        d.draw();
        d
    }

    fn draw(&mut self) {
        let app = &mut self.app;
        self.term
            .draw(|f| {
                ui::draw(f, app, None);
            })
            .unwrap();
    }

    fn press(&mut self, k: KeyEvent) {
        if on_key(&mut self.app, k, &mut self.armed) {
            self.left = true;
        }
        self.draw();
    }

    fn key(&mut self, code: KeyCode) {
        self.press(KeyEvent::new(code, KeyModifiers::NONE));
    }

    fn resize(&mut self, w: u16, h: u16) {
        self.term.backend_mut().resize(w, h);
        self.app.screen = (w, h);
        self.draw();
    }

    fn click(&mut self, x: u16, y: u16) {
        self.app.on_click(x, y);
        if let Some(key) = self.app.clicked.take() {
            self.press(key);
        }
        self.app.drop_tree_drag();
        self.draw();
    }

    /// Where `words` are on the screen: the last place, as a box lies over
    /// the desk.
    fn place(&self, words: &str) -> Option<(u16, u16)> {
        let buf = self.term.backend().buffer();
        let want: Vec<String> = words.chars().map(String::from).collect();
        let at = |x: u16, y: u16| {
            let mut x = x;
            want.iter().all(|g| {
                let there = x < buf.area.width && buf[(x, y)].symbol() == g;
                x += crate::text::width(g).max(1) as u16;
                there
            })
        };
        (0..buf.area.height)
            .rev()
            .flat_map(|y| (0..buf.area.width).map(move |x| (x, y)))
            .find(|&(x, y)| at(x, y))
    }

    fn click_on(&mut self, words: &str) {
        let Some((x, y)) = self.place(words) else {
            panic!("{words:?} is not on the screen:\n{}", self.screen());
        };
        self.click(x, y);
    }

    fn screen(&self) -> String {
        self.rows().join("\n")
    }

    fn keys(&mut self, codes: &[KeyCode]) {
        for &c in codes {
            self.key(c);
        }
    }

    fn ctrl(&mut self, c: char) {
        self.press(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    }

    fn typed(&mut self, s: &str) {
        for c in s.chars() {
            self.key(KeyCode::Char(c));
        }
    }

    fn rows(&self) -> Vec<String> {
        let buf = self.term.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    fn shows(&self, s: &str) -> bool {
        self.rows().iter().any(|r| r.contains(s))
    }

    /// Like [`shows`](Self::shows), for text a box may wrap over several lines (from rc14 a
    /// Settings notice wraps inside the box rather than widening it).
    fn shows_wrapped(&self, s: &str) -> bool {
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = self
            .box_rows()
            .iter()
            .map(|r| r.trim_matches(|c: char| c.is_whitespace() || "│┃║".contains(c)))
            .collect::<Vec<_>>()
            .join(" ");
        self.shows(s) || words(&text).contains(&words(s))
    }

    fn status(&self) -> String {
        self.rows().last().cloned().unwrap_or_default()
    }

    /// The whole screen as running text, for words that lie over several rows.
    fn said(&self) -> String {
        let rows = self.rows().join(" ");
        rows.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn info(&self) -> String {
        let rows = self.rows();
        rows[rows.len() - 2].clone()
    }

    fn menu_open(&self) -> bool {
        matches!(self.app.overlay, Overlay::Bar { .. })
    }

    /// Esc, the first title's letter, then each row by name: `menu(&["Tools",
    /// "Revision", "Check names…"])`.
    fn menu(&mut self, path: &[&str]) {
        let (title, rows) = path.split_first().expect("a menu");
        let title = crate::palette::Title::ALL
            .into_iter()
            .find(|t| t.label() == *title)
            .unwrap_or_else(|| panic!("no {title} menu"));
        if !self.menu_open() {
            self.key(KeyCode::Esc);
        }
        assert!(self.menu_open(), "Esc lights the bar");
        self.key(KeyCode::Char(title.letter()));
        for row in rows {
            self.choose(row);
        }
    }

    /// The screen's rows, only inside the Settings box while Settings is up
    /// (the page shows beside it from rc13).
    fn box_rows(&self) -> Vec<String> {
        if self.app.overlay != Overlay::Deck(crate::app::wros::Page::Settings) {
            return self.rows();
        }
        let a = self.app.settings_area.get();
        self.rows()
            .into_iter()
            .skip(a.y as usize)
            .take(a.height as usize)
            .map(|r| {
                r.chars()
                    .skip(a.x as usize)
                    .take(a.width as usize)
                    .collect()
            })
            .collect()
    }

    /// Down the menu screen that's up to the row starting `label`, and ↵.
    fn choose(&mut self, label: &str) {
        for _ in 0..40 {
            if self
                .box_rows()
                .iter()
                .any(|r| r.contains(&format!("▸ {label}")))
            {
                self.key(KeyCode::Enter);
                return;
            }
            self.key(KeyCode::Down);
        }
        panic!("no {label} row:\n{}", self.rows().join("\n"));
    }
}

fn isolate_desk_storage(app: &mut App, root: &Path) {
    let fixture = root.join(".grimoire/desk-fixture");
    app.commonplace
        .set_paths(fixture.join("library"), fixture.join("cache"));
    #[cfg(target_os = "linux")]
    app.commonplace.set_epub_data_dir(fixture.join("profile"));
    app.pair.set_record_dir(fixture.join("profile"));
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

// ---- Esc and the menu ---------------------------------------------------

#[test]
fn backend_events_keep_unicode_editing_save_and_undo_on_the_existing_path() {
    let mut desk = Desk::open(book("backend-events", true), 100, 30);
    desk.key(KeyCode::Tab);
    let before = desk.app.editor.text();
    for c in "Colemak é Ω".chars() {
        assert!(!crate::dispatch_event(
            &mut desk.app,
            Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)),
            &mut desk.armed
        ));
    }
    assert!(desk.app.editor.text().contains("Colemak é Ω"));
    crate::dispatch_event(
        &mut desk.app,
        Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL)),
        &mut desk.armed,
    );
    assert!(
        fs::read_to_string(first_scene(&desk.root))
            .unwrap()
            .contains("Colemak é Ω")
    );
    for _ in 0..20 {
        if desk.app.editor.text() == before {
            break;
        }
        crate::dispatch_event(
            &mut desk.app,
            Event::Key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL)),
            &mut desk.armed,
        );
    }
    assert_eq!(desk.app.editor.text(), before);
}

#[test]
fn backend_key_repeat_edits_but_key_release_does_not() {
    use ratatui::crossterm::event::KeyEventKind;
    let mut desk = Desk::open(book("backend-repeat", true), 100, 30);
    desk.key(KeyCode::Tab);
    let before = desk.app.editor.text();
    for kind in [
        KeyEventKind::Press,
        KeyEventKind::Repeat,
        KeyEventKind::Release,
    ] {
        crate::dispatch_event(
            &mut desk.app,
            Event::Key(KeyEvent::new_with_kind(
                KeyCode::Char('Ω'),
                KeyModifiers::NONE,
                kind,
            )),
            &mut desk.armed,
        );
    }
    assert_eq!(desk.app.editor.text().len(), before.len() + "ΩΩ".len());
    assert!(desk.app.editor.text().contains("ΩΩ"));
}

#[test]
fn backend_events_cannot_type_through_a_modal_or_treat_releases_as_typing() {
    let mut desk = Desk::open(book("backend-modal", true), 100, 30);
    desk.key(KeyCode::Tab);
    let before = desk.app.editor.text();
    let mut released = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
    released.kind = ratatui::crossterm::event::KeyEventKind::Release;
    crate::dispatch_event(&mut desk.app, Event::Key(released), &mut desk.armed);
    desk.key(KeyCode::Esc);
    crate::dispatch_event(
        &mut desk.app,
        Event::Paste("do not enter the hidden book".into()),
        &mut desk.armed,
    );
    assert_eq!(desk.app.editor.text(), before);
    crate::dispatch_event(&mut desk.app, Event::FocusLost, &mut desk.armed);
    assert_eq!(desk.app.editor.text(), before);
}

#[test]
fn esc_from_the_tree_opens_the_menu_and_esc_closes_it() {
    let mut d = Desk::open(book("esc-tree", true), 120, 35);
    assert_eq!(d.app.focus, Focus::Tree);
    d.key(KeyCode::Esc);
    assert!(matches!(d.app.overlay, Overlay::Bar { open: false, .. }));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(d.app.focus, Focus::Tree);
}

#[test]
fn closing_the_menu_leaves_you_in_the_editor() {
    let mut d = Desk::open(book("esc-editor", true), 120, 35);
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Editor);
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(d.app.focus, Focus::Editor);
}

#[test]
fn esc_clears_a_selection_before_it_opens_the_menu() {
    let mut d = Desk::open(book("esc-sel", true), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("Some words");
    // Drag across the first word, as with the mouse.
    let r = d.app.rect_editor;
    d.app.on_click(r.x, r.y);
    d.app.on_drag(r.x + 4, r.y);
    d.draw();
    assert!(d.app.editor.has_selection());
    d.key(KeyCode::Esc);
    assert!(!d.app.editor.has_selection());
    assert!(!d.menu_open());
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
}

#[test]
fn quit_grimoire_saves_and_leaves() {
    let root = book("quit", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root, 120, 35);
    d.key(KeyCode::Tab);
    d.typed("Zyx marker");
    d.menu(&["Power"]);
    // Up from the first row wraps to the last: Quit.
    d.key(KeyCode::Up);
    assert!(d.shows("▸ Quit"));
    d.key(KeyCode::Enter);
    assert!(d.left, "Enter on Quit leaves");
    let saved = fs::read_to_string(&scene).unwrap();
    assert!(saved.contains("Zyx marker"), "{saved}");
}

#[test]
fn a_wros_session_has_no_quit_and_ctrl_q_says_how_to_stop() {
    let mut d = Desk::open(book("no-quit", true), 120, 35);
    d.app.deck.quit_offered = false;
    d.key(KeyCode::Tab);
    assert!(!d.status().contains("Q quit"), "{}", d.status());
    d.ctrl('q');
    d.ctrl('q');
    assert!(!d.left, "Ctrl-Q never leaves a WrOS session");
    assert!(d.status().contains("Saved as you go"), "{}", d.status());
    // The menu's last row is no longer Quit, and the palette has no Quit either.
    d.key(KeyCode::Esc);
    d.key(KeyCode::Up);
    assert!(!d.shows("Quit Grimoire"));
    assert!(
        crate::palette::entries(&d.app)
            .iter()
            .all(|e| e.action != crate::palette::Action::Quit)
    );
}

#[test]
fn the_menu_acts_on_the_scene_being_written() {
    let mut d = Desk::open(book("menu-target", true), 120, 35);
    // The tree's cursor wanders off to Scene Three; then back to writing.
    d.keys(&[KeyCode::Down, KeyCode::Down]);
    d.key(KeyCode::Tab);
    d.menu(&["Project", "Delete…"]);
    match &d.app.overlay {
        Overlay::Confirm { name, .. } => assert_eq!(name, "Scene One"),
        other => panic!("expected the delete prompt, got {other:?}"),
    }
}

#[test]
fn the_palette_runs_the_same_actions() {
    let mut d = Desk::open(book("palette", true), 120, 35);
    d.ctrl('k');
    assert!(matches!(d.app.overlay, Overlay::Palette { .. }));
    d.typed("focus mode");
    d.key(KeyCode::Enter);
    assert!(d.app.focus_mode);
}

#[test]
fn typing_lock_in_the_palette_picks_lock() {
    let mut d = Desk::open(book("palette-lock", true), 120, 35);
    d.app.deck.lock_available = true;
    d.ctrl('k');
    d.typed("lock");
    d.draw();
    assert!(d.shows("▸ Lock"), "{}", d.rows().join("\n"));
}

#[test]
fn palette_lock_enter_requests_lock_and_respects_busy() {
    let mut d = Desk::open(book("palette-lock-run", true), 120, 35);
    d.app.deck.lock_available = true;
    d.app.deck.busy = true;
    d.ctrl('k');
    d.typed("lock");
    d.key(KeyCode::Enter);
    assert!(
        !d.app.deck.lock_requested,
        "a pending system request gets a moment to finish"
    );
    assert!(
        d.app.msg.contains("Locking in a moment"),
        "a lock that waits must say so; msg={:?}",
        d.app.msg
    );
    assert_eq!(d.app.overlay, Overlay::None);
    d.app.tick_deck();
    assert!(!d.app.deck.lock_requested);
    // It locks by itself once the request has finished,
    d.app.deck.busy = false;
    d.app.tick_deck();
    assert!(std::mem::take(&mut d.app.deck.lock_requested));
    d.app.tick_deck();
    assert!(!d.app.deck.lock_requested, "once");
    // and doesn't wait for one that takes long.
    d.app.deck.busy = true;
    d.app.request_console_lock();
    assert!(!d.app.deck.lock_requested);
    d.app.deck.lock_since =
        std::time::Instant::now().checked_sub(std::time::Duration::from_secs(4));
    d.app.tick_deck();
    assert!(std::mem::take(&mut d.app.deck.lock_requested));
    d.app.deck.busy = false;
    d.ctrl('k');
    d.typed("lock");
    d.key(KeyCode::Enter);
    assert!(
        d.app.deck.lock_requested,
        "Ctrl-K, lock, Enter must request lock when idle and lock_available; overlay={:?} msg={:?} notices={:?}",
        d.app.overlay,
        d.app.msg,
        d.app.deck.shell.notices.latest(),
    );
}

// ---- the bottom bars -----------------------------------------------------

fn info_book(tag: &str, width: u16) -> Desk {
    let mut d = Desk::open(book(tag, true), width, 24);
    let scene = d.app.open.unwrap();
    let chapter = d.app.parents[scene].unwrap();
    d.app.project.meta.title = "Project".into();
    d.app.project.nodes[chapter].title = "Chapter".into();
    d.app.project.nodes[scene].title = "Scene".into();
    let text = "One two three four five.";
    d.app.project.nodes[scene].body = text.into();
    d.app.editor.set_text(text);
    d
}

#[test]
fn write_info_with_tree_shows_scene_details_not_path() {
    let mut d = info_book("info-with-tree", 100);
    d.app.deck.state.current_mut().outline = true;
    let scene = &mut d.app.project.nodes[d.app.open.unwrap()];
    scene.set_meta("status", "draft");
    scene.set_meta("target", "2500");
    scene.stat = Some(grimoire_core::sync::Stat {
        modified: Some(std::time::SystemTime::now() - Duration::from_secs(14 * 60)),
        ..Default::default()
    });
    d.draw();
    assert!(!d.app.rect_tree.is_empty());
    let info = d.info();
    // The goal is in the editor's title (words / goal), so it isn't repeated here.
    assert_eq!(info.trim(), "draft · edited 14 min ago");
    for repeated in ["Project", "Chapter", "Scene", "· 5", "goal", "2,500"] {
        assert!(!info.contains(repeated), "{info}");
    }
    d.app.editor.select_all();
    d.draw();
    assert_eq!(d.info().trim(), "5 words selected");
}

#[test]
fn write_info_without_tree_names_only_the_project() {
    // The editor's title shows the chapter, scene and words; with the outline hidden, only the
    // project's name is shown nowhere else.
    let mut d = info_book("info-without-tree", 100);
    d.app.deck.state.current_mut().outline = false;
    d.draw();
    let info = d.info();
    assert!(info.trim().starts_with("Project"), "{info}");
    for repeated in ["Chapter", "Scene", "· 5"] {
        assert!(!info.contains(repeated), "{info}");
    }
}

#[test]
fn read_outline_study_info_replaces_their_header_row() {
    use crate::app::outline::DeskView;

    let fixture = tempfile::tempdir().unwrap();
    let mut d = info_book("desk-info-rows", 100);
    d.app.commonplace.set_paths(
        fixture.path().join("Commonplace"),
        fixture.path().join("cache"),
    );
    for (view, row, content, heading, keys) in [
        (
            DeskView::Read,
            2,
            "No matching works",
            "0 works",
            "Enter Editions",
        ),
        (
            DeskView::Outline,
            1,
            "No notes here yet",
            "Outline · Today",
            "N New note",
        ),
        (DeskView::Study, 2, "No cards due", "All cards", "F Filter"),
    ] {
        d.app.switch_desk_view(view);
        d.draw();
        let rows = d.rows();
        let info_row = rows.len() - 2;
        assert!(rows[row].contains(content), "{:?}", rows[row]);
        assert!(rows[info_row].contains(heading), "{:?}", rows[info_row]);
        assert!(!rows[..=row].iter().any(|line| line.contains(heading)));
        assert!(
            rows[row + 1..info_row]
                .iter()
                .any(|line| line.contains(keys))
        );
    }
}

#[test]
fn progress_bar_scales_with_screen_width() {
    let mut d = info_book("progress-free-width", 120);
    let total = d.app.project.total_words();
    assert!(total > 0);
    d.app.project.meta.target_words = 2 * total;
    d.draw();
    let row = d.status();
    let bar: Vec<_> = row.match_indices(['━', '─']).collect();
    assert_eq!(bar.len(), 14);
    let buf = d.term.backend().buffer();
    for (i, (byte, symbol)) in bar.into_iter().enumerate() {
        let x = row[..byte].chars().count() as u16;
        let cell = &buf[(x, buf.area.height - 1)];
        let (want, color) = if i < 7 {
            ("━", d.app.theme.accent)
        } else {
            ("─", d.app.theme.dim)
        };
        assert_eq!((symbol, cell.fg), (want, color));
    }
}

const MARQUEE_TITLE: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789";

fn playing_desk(tag: &str) -> Desk {
    let mut d = info_book(tag, 80);
    d.app.deck.state.low_power = false;
    d.app.music.state = crate::music::State::Playing(crate::music::Track {
        title: MARQUEE_TITLE.into(),
        artist: String::new(),
        progress: 0.0,
        duration: 180.0,
        playing: true,
    });
    d.app.msg.clear();
    d
}

#[test]
fn message_wins_over_now_playing() {
    let mut d = playing_desk("marquee-message");
    d.draw();
    assert!(d.status().contains("♪ ABC"));
    d.app.msg = "Export complete".into();
    d.draw();
    assert!(d.status().trim_end().ends_with("Export complete"));
    assert!(!d.status().contains('♪'));
    assert!(d.app.marquee.is_none());
    d.app.msg.clear();
    d.draw();
    assert!(d.status().contains("♪ ABC"));
}

#[test]
fn now_playing_scrolls_when_idle() {
    let mut d = playing_desk("marquee-scroll");
    d.draw();
    assert!(d.status().contains("♪ ABC"));
    let marquee = d.app.marquee.as_mut().unwrap();
    let first_step = marquee.next_frame();
    marquee.advance(first_step - Duration::from_millis(1));
    assert_eq!(marquee.next_frame(), first_step);
    marquee.advance(first_step);
    assert_eq!(
        marquee.next_frame(),
        first_step + Duration::from_millis(300)
    );
    d.draw();
    assert!(d.status().contains("♪ BCD"));

    let marquee = d.app.marquee.as_mut().unwrap();
    for _ in 0..MARQUEE_TITLE.chars().count() {
        let step = marquee.next_frame();
        marquee.advance(step);
        if marquee.next_frame() - step == Duration::from_secs(2) {
            break;
        }
    }
    d.draw();
    assert!(d.status().trim_end().ends_with("0123456789"));
    let marquee = d.app.marquee.as_mut().unwrap();
    marquee.advance(marquee.next_frame());
    d.draw();
    assert!(d.status().contains("♪ ABC"));
}

#[test]
fn marquee_still_without_motion() {
    let mut d = playing_desk("marquee-still");
    d.draw();
    let marquee = d.app.marquee.as_mut().unwrap();
    marquee.advance(marquee.next_frame());
    d.app.deck.state.low_power = true;
    d.draw();
    let row = d.status();
    assert!(
        row.contains("♪ ABC") && row.trim_end().ends_with('…'),
        "{row}"
    );
    assert!(d.app.marquee.is_none());
    d.draw();
    assert_eq!(d.status(), row);
}

#[test]
fn widget_click_targets() {
    use crate::gauges::Widget;

    let mut d = info_book("widget-targets", 80);
    d.app.deck.gauges = crate::gauges::Gauges {
        battery: Some(76),
        volume: Some(70),
        wifi: Some(crate::gauges::Wifi::from_link(40.0)),
        ..Default::default()
    };
    d.app.deck.clock = "14:07".into();
    d.draw();
    let info = d.info();
    let expected = [
        ("▐▂▄▆ ▌ ▴▌", Widget::Wifi),
        ("▐♪ ▌70% ▴▌", Widget::Sound),
        ("▐▮ ▌76% ▴▌", Widget::Battery),
        ("▐ ▌14:07 ▴▌", Widget::Clock),
    ];
    let hits: Vec<_> = expected
        .into_iter()
        .map(|(text, widget)| {
            let x = info[..info.find(text).unwrap()].chars().count() as u16;
            (
                ratatui::layout::Rect::new(x, 22, text.chars().count() as u16, 1),
                widget,
            )
        })
        .collect();
    assert_eq!(d.app.widget_hits(), hits.as_slice());
    d.app.focus_mode = true;
    d.draw();
    assert!(d.app.widget_hits().is_empty());
}

fn widget_desk(tag: &str) -> Desk {
    let mut d = Desk::open(book(tag, true), 100, 30);
    d.app.deck.gauges = crate::gauges::Gauges {
        battery: Some(76),
        battery_minutes: Some(135),
        light: Some(50),
        volume: Some(70),
        wifi: Some(crate::gauges::Wifi::from_link(40.0)),
        wifi_radio: Some(true),
        ..Default::default()
    };
    d.app.deck.clock = "14:07".into();
    d.draw();
    d
}

#[test]
fn native_bar_keycaps_draw_their_edges_padding_values_and_states() {
    use crate::gauges::Widget;
    use ratatui::style::Color;

    let mut d = widget_desk("native-keycaps");
    d.app.tile_glyphs = true;
    d.draw();
    let band = d.app.theme.border;
    let value = Color::Rgb(100, 100, 111);
    let icon = Color::Rgb(46, 46, 55);
    let buf = d.term.backend().buffer();
    for (&(rect, kind), (glyphs, text)) in d.app.widget_hits().iter().zip([
        ("\u{E148}\u{E149}", ""),
        ("\u{E168}\u{E169}", "70%"),
        ("\u{E15A}\u{E15B}", "76%"),
        ("◷ ", "14:07"),
    ]) {
        let cell = |offset| &buf[(rect.x + offset, rect.y)];
        let end = rect.width - 1;
        assert_eq!(
            (cell(0).symbol(), cell(0).fg, cell(0).bg),
            ("▐", icon, band),
            "{kind:?}"
        );
        for (offset, glyph) in [
            (1, &glyphs.chars().next().unwrap().to_string()),
            (2, &glyphs.chars().nth(1).unwrap().to_string()),
        ] {
            assert_eq!(
                (cell(offset).symbol(), cell(offset).bg),
                (glyph.as_str(), icon)
            );
        }
        assert_eq!((cell(3).symbol(), cell(3).bg), (" ", icon));
        assert_eq!(
            (cell(4).symbol(), cell(4).fg, cell(4).bg),
            ("▌", icon, value)
        );
        for (offset, ch) in (5..).zip(text.chars().chain([' ', '▴'])) {
            assert_eq!(cell(offset).symbol(), ch.to_string());
            assert_eq!(cell(offset).bg, value);
        }
        assert_eq!(
            (cell(end).symbol(), cell(end).fg, cell(end).bg),
            ("▌", value, band)
        );
        assert_eq!((cell(end + 1).symbol(), cell(end + 1).bg), (" ", band));
    }

    let wifi = d.app.widget_hits()[0].0;
    let sound = d.app.widget_hits()[1].0;
    let battery = d.app.widget_hits()[2].0;
    let sound_ink = buf[(sound.x + 1, sound.y)].fg;
    d.app.bar_hover(sound.x + 1, sound.y);
    d.draw();
    let hover = d.term.backend().buffer();
    assert_eq!(hover[(sound.x + 5, sound.y)].bg, sound_ink);
    assert_eq!(
        hover[(sound.x + 1, sound.y)].fg,
        hover[(sound.x + 5, sound.y)].fg
    );
    assert_eq!(
        hover[(sound.right() - 2, sound.y)].fg,
        hover[(sound.x + 5, sound.y)].fg
    );

    d.app.bar_hover(0, 0);
    d.app.deck.gauges.battery = Some(12);
    d.draw();
    let low = d.term.backend().buffer();
    assert_eq!(low[(battery.x + 5, battery.y)].bg, d.app.theme.warn);
    assert_eq!(
        low[(battery.x + 1, battery.y)].fg,
        Color::Rgb(255, 255, 255)
    );
    assert_eq!(
        low[(battery.x + 5, battery.y)].fg,
        Color::Rgb(255, 255, 255)
    );
    assert_eq!(
        low[(battery.right() - 2, battery.y)].fg,
        Color::Rgb(255, 255, 255)
    );

    d.app.deck.gauges.charging = true;
    d.app.deck.gauges.muted = true;
    d.app.deck.gauges.wifi = Some(crate::gauges::Wifi::Off);
    d.draw();
    let buf = d.term.backend().buffer();
    for (&(rect, kind), (expected, glyph, text)) in d.app.widget_hits().iter().zip([
        (Widget::Wifi, "\u{E140}", " ▴"),
        (Widget::Sound, "\u{E16A}", " ▴"),
        (Widget::Battery, "\u{E160}", "12% ▴"),
    ]) {
        assert_eq!(kind, expected);
        assert_eq!(buf[(rect.x + 1, rect.y)].symbol(), glyph);
        assert_eq!(buf[(rect.x + 5, rect.y)].bg, value);
        let cells: String = (rect.x + 5..rect.right() - 1)
            .map(|x| buf[(x, rect.y)].symbol())
            .collect();
        assert_eq!(cells, text);
    }
    assert_eq!(d.app.widget_hits()[0].0.width, wifi.width);
}

#[test]
fn console_keycaps_keep_the_words_and_reverse_only_the_lit_one() {
    use ratatui::style::Color;

    let mut d = widget_desk("console-keycaps");
    d.app.linux_console = true;
    d.app.deck.gauges.charging = true;
    d.draw();
    assert!(
        d.info()
            .ends_with("[Wi-Fi 2/3] [Vol 70%] [Bat 76%+] [14:07] ")
    );
    d.app.console_bar_cue = true;
    d.draw();
    let (sound, _) = d.app.widget_hits()[1];
    d.app.bar_hover(sound.right() - 1, sound.y);
    d.draw();
    assert!(
        d.info()
            .ends_with("[Wi-Fi 2/3 ▴] [Vol 70% ▴] [Bat 76%+ ▴] [14:07 ▴] ")
    );
    let buf = d.term.backend().buffer();
    for x in 0..buf.area.width {
        let cell = &buf[(x, sound.y)];
        assert_eq!(
            cell.modifier.contains(Modifier::REVERSED),
            (sound.x..sound.right()).contains(&x)
        );
        assert_eq!(cell.bg, Color::Reset);
    }

    d.app.linux_console = false;
    d.app.console_bar_cue = false;
    d.app.theme.border = Color::Blue;
    d.draw();
    assert!(d.info().contains("[Vol 70%] [Bat 76%+]"));
}

#[test]
#[cfg(target_os = "linux")]
fn native_clock_uses_the_bar_palette_and_sky_inks() {
    use crate::app::wros::bar_clock::Face;
    use ratatui::style::Color;
    use wros_graphics::clock::ClockCell;

    let mut d = widget_desk("native-clock-inks");
    d.app.tile_glyphs = true;
    let rgb = |colour| match colour {
        Color::Rgb(r, g, b) => [r, g, b],
        _ => panic!("clock requires RGB"),
    };
    for light in [false, true] {
        if light {
            d.app.theme.border = Color::Rgb(222, 216, 201);
        }
        for (hour, minute, second) in [(9, 0, 12), (13, 10, 20)] {
            let time = chrono::NaiveTime::from_hms_opt(hour, minute, second).unwrap();
            d.app.deck.bar_clock.face = Some(Face::at(time, None));
            d.app.deck.clock = time.format("%H:%M").to_string();
            d.app.bar_hover(0, 0);
            d.draw();
            let [(wifi, _), _, (battery, _), (clock, _)] = d.app.widget_hits() else {
                panic!("all controls fit")
            };
            let clock = *clock;
            let buf = d.term.backend().buffer();
            let [moon, sun] = [wifi, battery].map(|rect| rgb(buf[(rect.x + 1, rect.y)].fg));
            let left = ClockCell::decode(buf[(clock.x + 1, clock.y)].symbol()).unwrap();
            let right = ClockCell::decode(buf[(clock.x + 2, clock.y)].symbol()).unwrap();
            let (hours, seconds) = if hour < 12 { (sun, moon) } else { (moon, sun) };
            assert_eq!(right.pixel(0, 0), Some(hours));
            assert_eq!(right.pixel(1, 1), Some(seconds));
            assert_eq!(
                left.pixel(7, 10),
                Some(if light { [0x14; 3] } else { [0xf2, 0xef, 0xe6] })
            );
            let sky = left.pixel(7, 7).unwrap();
            if light {
                assert!(
                    crate::theme::contrast(
                        Color::Rgb(sky[0], sky[1], sky[2]),
                        buf[(clock.x + 1, clock.y)].bg
                    )
                    .unwrap()
                        >= 3.0
                );
            } else {
                assert_eq!(sky, [0x2f, 0xb6, 0xff]);
            }

            d.app.bar_hover(clock.x, clock.y);
            d.draw();
            let buf = d.term.backend().buffer();
            let single = rgb(buf[(clock.x + 5, clock.y)].fg);
            let left = ClockCell::decode(buf[(clock.x + 1, clock.y)].symbol()).unwrap();
            let right = ClockCell::decode(buf[(clock.x + 2, clock.y)].symbol()).unwrap();
            assert_eq!(
                [
                    right.pixel(0, 0),
                    right.pixel(1, 1),
                    left.pixel(7, 10),
                    left.pixel(7, 7)
                ],
                [Some(single); 4]
            );
        }
    }
}

fn click_widget(d: &mut Desk, kind: crate::gauges::Widget) -> ratatui::layout::Rect {
    let &(rect, _) = d
        .app
        .widget_hits()
        .iter()
        .find(|(_, widget)| *widget == kind)
        .unwrap();
    d.app.on_click(rect.x, rect.y);
    d.draw();
    rect
}

#[test]
fn each_widget_opens_its_popup_above_it() {
    use crate::gauges::Widget;

    let mut d = widget_desk("widgets-above");
    d.app.deck.shell.wifi_networks = Some(Vec::new());
    let before = d.term.backend().buffer().clone();
    for (kind, link) in [
        (Widget::Wifi, "Network settings…"),
        (Widget::Sound, "Sound settings…"),
        (Widget::Battery, "Battery settings…"),
        (Widget::Clock, "Date and time settings…"),
    ] {
        let rect = click_widget(&mut d, kind);
        assert!(matches!(d.app.overlay, Overlay::Widget { kind: k, .. } if k == kind));
        let y = rect.y - 1;
        assert!(d.rows()[usize::from(y)].contains(link));
        let t = &d.app.theme;
        let buf = d.term.backend().buffer();
        assert_eq!(
            buf[(rect.right() - 1, y)].bg,
            crate::app::overlays::bar::bar_band(t, false).unwrap_or(t.sel)
        );
        assert_eq!(
            buf[(rect.right(), y)],
            before[(rect.right(), y)],
            "nothing beside it changes"
        );
        assert_eq!(
            buf[(rect.x, rect.y)].symbol(),
            before[(rect.x, rect.y)].symbol()
        );
        d.key(KeyCode::Esc);
    }
}

#[test]
fn clock_popup_shows_month() {
    use crate::app::shell::{Panel, Route};
    use crate::gauges::Widget;

    let mut d = widget_desk("widget-month");
    metric_clock(&mut d);
    click_widget(&mut d, Widget::Clock);
    assert!(d.shows("Sunday, October 25, 2026"));
    assert!(d.shows("October 2026"));
    assert!(d.shows("Mon  Tue  Wed  Thu  Fri  Sat  Sun"));
    assert!(d.shows("25*"));
    assert!(d.shows("31"));
    d.keys(&[KeyCode::End, KeyCode::Enter]);
    assert_eq!(
        d.app.deck.shell.nav.current(),
        Route::Panel(Panel::DateTime)
    );
}

#[test]
fn popup_closes_on_esc_and_outside_click() {
    use crate::gauges::Widget;

    let mut d = widget_desk("widgets-dismiss");
    let rect = click_widget(&mut d, Widget::Battery);
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    click_widget(&mut d, Widget::Battery);
    d.app.on_click(0, 0);
    assert_eq!(d.app.overlay, Overlay::None);
    click_widget(&mut d, Widget::Battery);
    d.app.on_click(rect.x, rect.y);
    assert_eq!(d.app.overlay, Overlay::None);
    click_widget(&mut d, Widget::Battery);
    d.app.on_right_click(0, 0);
    assert_eq!(d.app.overlay, Overlay::None);
}

#[test]
fn find_anything_opens_widget_by_name() {
    use crate::gauges::Widget;

    let mut d = widget_desk("widgets-find-anything");
    d.app.focus_mode = true;
    d.app.deck.shell.wifi_networks = Some(Vec::new());
    d.draw();
    assert!(d.app.widget_hits().is_empty());
    d.press(KeyEvent::new(
        KeyCode::Modifier(ModifierKeyCode::LeftSuper),
        KeyModifiers::NONE,
    ));
    d.typed("Wi-Fi");
    d.key(KeyCode::Enter);
    assert!(matches!(
        d.app.overlay,
        Overlay::Widget {
            kind: Widget::Wifi,
            ..
        }
    ));
    assert!(d.shows("Network settings…"));
}

#[test]
fn wifi_volume_battery_and_clock_sit_at_the_right_of_the_info_bar() {
    let mut d = Desk::open(book("status-gauges", true), 100, 30);
    assert!(!d.info().contains('▮'), "nothing read, nothing shown");
    d.app.deck.gauges = crate::gauges::Gauges {
        battery: Some(76),
        charging: false,
        light: Some(50),
        volume: Some(70),
        muted: false,
        wifi: Some(crate::gauges::Wifi::from_link(40.0)),
        ..crate::gauges::Gauges::default()
    };
    d.app.deck.clock = "14:07".into();
    d.draw();
    let status = d.info();
    assert!(
        status
            .trim_end()
            .ends_with("▐▂▄▆ ▌ ▴▌ ▐♪ ▌70% ▴▌ ▐▮ ▌76% ▴▌ ▐ ▌14:07 ▴▌"),
        "{status}"
    );
    assert!(!status.contains('☀'), "the light only after its key");
    // Two of three bars lit.
    let row = d.term.backend().buffer().area.height - 2;
    let x = status
        .find('▂')
        .map(|b| status[..b].chars().count() as u16)
        .unwrap();
    let buf = d.term.backend().buffer();
    assert_ne!(
        buf[(x + 1, row)].fg,
        buf[(x + 2, row)].fg,
        "lit bars differ from the unlit one"
    );
    // A brightness key shows the light for a moment.
    let mut brighter = d.app.deck.gauges;
    brighter.light = Some(60);
    d.app.set_gauges(brighter, std::time::Instant::now());
    d.draw();
    assert!(d.info().contains("☀60%"), "{}", d.info());
    // The console spells them out.
    d.app.linux_console = true;
    d.draw();
    assert!(
        d.info()
            .contains("[Wi-Fi 2/3] [Vol 70%] Light 60% [Bat 76%] [14:07]"),
        "{}",
        d.info()
    );
    d.app.linux_console = false;
    // A battery reading by itself does not add chrome in focus mode.
    d.app.focus_mode = true;
    d.draw();
    assert!(!d.status().contains('▮'), "{}", d.status());
    d.app.deck.gauges.battery = Some(9);
    d.draw();
    assert!(!d.status().contains('▮'), "{}", d.status());
}

#[test]
fn dropdown_leaves_the_page_around_it_alone() {
    use crate::app::overlays::BarHit;
    use crate::palette::Title;
    use ratatui::style::Color;

    let mut d = Desk::open(book("dropdown-edges", true), 120, 35);
    d.app
        .editor
        .set_text(&("Visible writing fills this line. ".repeat(8) + "\n").repeat(25));
    d.draw();
    let before = d.term.backend().buffer().clone();
    d.menu(&["File"]);
    let hits = d.app.bar_hits.borrow();
    let hit = |want| hits.iter().find(|(_, h)| *h == want).unwrap().0;
    let title = hit(BarHit::Title(Title::File));
    let first = hit(BarHit::Row(0));
    let second = hit(BarHit::Row(1));
    let last = hits
        .iter()
        .filter_map(|(r, h)| matches!(h, BarHit::Row(_)).then_some(*r))
        .next_back()
        .unwrap();
    let t = &d.app.theme;
    let buf = d.term.backend().buffer();
    assert_eq!(first.y, title.y + 1);
    assert_eq!(buf[(first.x, first.y)].bg, t.accent);
    assert_eq!(buf[(first.x, first.y)].fg, Color::Black);
    assert_eq!(
        buf[(second.x, second.y)].bg,
        crate::app::overlays::bar::bar_band(t, false).unwrap_or(t.sel)
    );
    let right = first.right() + 1;
    let bottom = last.bottom();
    let beside = (first.y + 1..bottom)
        .map(|y| (right, y))
        .chain((first.x..=right).map(|x| (x, bottom)));
    for (x, y) in beside {
        assert_eq!(buf[(x, y)], before[(x, y)], "nothing beside it changes");
    }
}

#[test]
fn console_dropdown_keeps_its_edges_and_status_line() {
    use crate::app::overlays::BarHit;
    use ratatui::style::Color;

    let mut d = Desk::open(book("console-dropdown", true), 80, 16);
    d.app.linux_console = true;
    d.draw();
    d.menu(&["File"]);
    let hits = d.app.bar_hits.borrow();
    let first = hits.iter().find(|(_, h)| *h == BarHit::Row(0)).unwrap().0;
    let second = hits.iter().find(|(_, h)| *h == BarHit::Row(1)).unwrap().0;
    let buf = d.term.backend().buffer();
    let t = d.app.theme.for_console();
    assert_eq!(buf[(first.x - 1, first.y)].symbol(), "│");
    assert_eq!(buf[(first.right(), first.y)].symbol(), "│");
    assert_eq!(buf[(first.x, first.y)].bg, t.accent);
    assert_eq!(buf[(first.x, first.y)].fg, Color::Black);
    assert_eq!(buf[(second.x, second.y)].bg, Color::Blue);
    assert!(
        hits.iter()
            .all(|(r, h)| !matches!(h, BarHit::Row(_)) || r.bottom() < buf.area.bottom())
    );
}

#[test]
fn the_top_and_bottom_bars_sit_on_a_band_of_the_themes_border_colour() {
    // rc14: the bars were bare black under the bordered panes. They frame the screen now, in the
    // theme's own line colour, and the word-count meter is a line like the music player's
    // instead of full-height shaded blocks that read as a second row.
    let mut d = Desk::open(book("bar-band", true), 120, 30);
    let border = d.app.theme.border;
    let buf = d.term.backend().buffer().clone();
    let last = buf.area.height - 1;
    for x in [0, 60, 119] {
        assert_eq!(buf[(x, 0)].bg, border, "menu bar at column {x}");
        assert_eq!(buf[(x, last - 1)].bg, border, "info bar at column {x}");
        assert_eq!(buf[(x, last)].bg, border, "progress bar at column {x}");
    }
    assert_eq!(
        buf[(60, 10)].bg,
        ratatui::style::Color::Reset,
        "the page keeps its own ground"
    );
    let status = d.status();
    assert!(!status.contains('▓') && !status.contains('░'), "{status}");
    assert!(
        status.contains("──────────"),
        "an empty goal is a dim line: {status}"
    );
    // A lit title keeps its highlight on the band.
    d.key(KeyCode::Esc);
    let sel = d.app.theme.sel;
    assert!(
        (0..120).any(|x| d.term.backend().buffer()[(x, 0)].bg == sel),
        "the lit title keeps its own shade"
    );
    d.key(KeyCode::Esc);
    // The console has sixteen colours: no band there.
    d.app.linux_console = true;
    d.draw();
    let buf = d.term.backend().buffer();
    assert_eq!(buf[(60, 0)].bg, ratatui::style::Color::Reset);
    assert_eq!(buf[(60, last - 1)].bg, ratatui::style::Color::Reset);
    assert_eq!(buf[(60, last)].bg, ratatui::style::Color::Reset);
}

#[test]
fn a_long_grey_notice_wraps_inside_the_settings_box_instead_of_widening_it() {
    // rc14: a box opened at its rows' width, then a long notice arrived (a status refresh, an
    // update or backup line) and stretched it nearly across the screen. The width comes from what
    // stays put (title, rows, keys); the notice wraps inside it.
    let mut d = Desk::open(book("box-notice", true), 170, 48);
    d.app.open_settings_page(crate::app::shell::Route::Category(
        crate::app::shell::Category::System,
    ));
    d.draw();
    let before = d.app.settings_area.get();
    assert!(
        before.width < 100,
        "a short page makes a modest box: {before:?}"
    );
    let words = "Not staged: no backup of this project in the last 24 hours. Create one in \
                 Settings, Backups and accounts, Backups, then come back to this page to stage it.";
    d.app.deck.note = words.into();
    d.draw();
    let after = d.app.settings_area.get();
    assert_eq!(
        after.width, before.width,
        "the notice doesn't widen the box"
    );
    let inside = d.box_rows().join("\n");
    assert!(d.shows_wrapped(words), "the notice wraps, whole:\n{inside}");
    assert!(
        !d.box_rows().iter().any(|r| r.contains(words)),
        "on more than one line:\n{inside}"
    );
}

#[test]
fn narrow_screens_keep_the_message_whole_and_drop_the_clock_first() {
    let mut d = info_book("status-narrow-gauges", 52);
    d.app.linux_console = true;
    d.app.deck.state.current_mut().outline = false;
    d.app.deck.gauges = crate::gauges::Gauges {
        battery: Some(76),
        volume: Some(70),
        wifi: Some(crate::gauges::Wifi::from_link(60.0)),
        ..Default::default()
    };
    d.app.deck.clock = "14:07".into();
    d.app.msg = "Message intact".into();
    d.draw();
    let status = d.status();
    assert!(status.contains("Message intact"), "{status}");
    let info = d.info();
    assert!(
        info.contains("Bat 76%"),
        "the battery stays longest: {info}"
    );
    assert!(!info.contains("14:07"), "the clock goes first: {info}");
}

#[test]
fn top_bar_shows_tiles_menus_marks_and_power() {
    let (root, _, _) = conflicted("top-bar");
    let mut d = Desk::open(root, 170, 48);
    d.app.deck.backup_mark = Some(app::BackupMark::Done);
    let menus = "│ File  Edit  View  Project  Tools  Settings  Help";
    assert!(!d.app.tile_glyphs);

    d.app.linux_console = true;
    d.draw();
    let top = &d.rows()[0];
    assert!(top.starts_with(&format!(" W r O S {menus}")), "{top}");
    assert!(top.ends_with("1 conflict  saved  backed up Power"), "{top}");
    let buf = d.term.backend().buffer();
    assert!(buf[(167, 0)].modifier.contains(Modifier::UNDERLINED));

    // Two cells a tile in both: the native renderer's squares sit where the console's letters do.
    d.app.linux_console = false;
    d.app.tile_glyphs = true;
    d.draw();
    let top = &d.rows()[0];
    let tiles = concat!(
        " \u{E130}\u{E131}",
        "\u{E122}\u{E123}",
        "\u{E124}\u{E125}",
        "\u{E126}\u{E127}",
    );
    assert!(top.starts_with(&format!("{tiles}{menus}")), "{top}");
    assert!(top.ends_with("⚠ 1  ✓  ⇅ \u{E128}\u{E129}"), "{top}");
    // With its menu open, the power tile is lit like the current view's.
    d.app.on_click(169, 0);
    d.draw();
    let buf = d.term.backend().buffer();
    assert_eq!(buf[(168, 0)].symbol(), "\u{E138}");
    assert_eq!(buf[(169, 0)].symbol(), "\u{E139}");
    assert_eq!(buf[(168, 0)].fg, d.app.theme.accent);
}

#[test]
fn native_tiles_survive_opening_another_project() {
    let mut d = Desk::open(book("native-tiles-first-project", true), 120, 35);
    let other = Desk::open(book("native-tiles-next-project", true), 120, 35);
    d.app.tile_glyphs = true;
    let check_tiles = |d: &mut Desk| {
        d.draw();
        let top = &d.rows()[0];
        assert!(
            top.starts_with(" \u{E130}\u{E131}\u{E122}\u{E123}\u{E124}\u{E125}\u{E126}\u{E127}│"),
            "{top}"
        );
        assert!(top.ends_with("\u{E128}\u{E129}"), "{top}");
    };
    check_tiles(&mut d);
    assert!(d.app.open_book(&other.root));
    check_tiles(&mut d);
}

#[test]
fn current_tile_is_filled_and_due_letter_lights_up() {
    use crate::app::outline::DeskView;
    use crate::app::overlays::BarHit;
    use grimoire_brain::bounded_store::PagedBrain;
    use grimoire_brain::model::Place;
    use ratatui::layout::Rect;
    use ratatui::style::Color;

    let fixture = tempfile::tempdir().unwrap();
    let library = fixture.path().join("Commonplace");
    let cache = fixture.path().join("cache");
    let mut store = PagedBrain::open_library(&library, &cache).unwrap();
    store
        .create_note_with_text(Place::default(), "One prompt :: One answer")
        .unwrap();
    drop(store);

    let mut d = Desk::open(book("tile-due", true), 170, 48);
    d.app.tile_glyphs = true;
    d.draw();
    let t = &d.app.theme;
    assert_eq!(d.term.backend().buffer()[(7, 0)].fg, t.dim);
    d.app.commonplace.set_paths(library, cache);
    d.app.switch_desk_view(DeskView::Study);
    d.app.switch_desk_view(DeskView::Write);
    d.app.deck.gauges.wifi = Some(crate::gauges::Wifi::from_link(40.0));
    d.app.deck.gauges.volume = Some(70);
    d.app.deck.gauges.battery = Some(76);
    d.app.deck.clock = "14:07".into();
    for glyphs in [false, true] {
        d.app.switch_desk_view(DeskView::Write);
        d.app.tile_glyphs = glyphs;
        d.app.linux_console = !glyphs;
        d.draw();
        let buf = d.term.backend().buffer();
        let t = d.app.theme.for_console();
        let mut study_fill = t.accent;
        for (n, view) in DeskView::MAIN.into_iter().enumerate() {
            let x = 1 + 2 * n as u16;
            let tile = Rect::new(x, 0, 2, 1);
            assert!(
                d.app
                    .bar_hits
                    .borrow()
                    .contains(&(tile, BarHit::Tile(view)))
            );
            if glyphs {
                let (cap, _) = d.app.widget_hits()[n];
                assert_eq!(buf[(x, 0)].fg, buf[(cap.x + 1, cap.y)].fg);
                assert_eq!(buf[(x + 1, 0)].fg, buf[(x, 0)].fg);
                study_fill = buf[(x, 0)].fg;
            } else if view == DeskView::Write {
                assert_eq!(buf[(x, 0)].bg, t.accent);
                assert_eq!(buf[(x + 1, 0)].bg, t.accent);
            } else {
                assert_eq!(
                    buf[(x, 0)].fg,
                    if view == DeskView::Study {
                        t.warn
                    } else {
                        t.dim
                    }
                );
            }
        }
        if glyphs {
            assert_eq!(buf[(1, 0)].symbol(), "\u{E130}");
        }

        d.app.switch_desk_view(DeskView::Study);
        d.draw();
        let buf = d.term.backend().buffer();
        if glyphs {
            assert_eq!(buf[(7, 0)].symbol(), "\u{E136}");
            assert_eq!(buf[(8, 0)].symbol(), "\u{E137}");
            assert_eq!(buf[(7, 0)].fg, study_fill);
            assert_eq!(buf[(1, 0)].symbol(), "\u{E120}");
        } else {
            for x in 7..9 {
                assert_eq!(buf[(x, 0)].bg, t.accent);
            }
            assert_eq!(buf[(7, 0)].fg, Color::Black);
        }
    }
}

#[test]
fn narrow_bar_drops_titles_before_power() {
    let (root, _, _) = conflicted("narrow-top-bar");
    // rc31's two-cell tiles leave room for every title at 80 columns; 72 is too narrow for Help.
    let mut d = Desk::open(root, 72, 24);
    d.app
        .project
        .nodes
        .iter_mut()
        .find(|n| n.kind != grimoire_core::project::Kind::Category)
        .unwrap()
        .dirty = true;
    d.app.save_state = app::SaveState::Failed("disk full".into());
    d.app.deck.backup_mark = Some(app::BackupMark::Done);
    for (glyphs, console, marks, power) in [
        (true, false, "⚠ 1  ● 1  ⇅", "\u{E128}\u{E129}"),
        (false, false, "⚠ 1  ● 1  ⇅", "Power"),
        (false, true, "1 conflict  1 not saved  backed up", "Power"),
    ] {
        d.app.tile_glyphs = glyphs;
        d.app.linux_console = console;
        d.draw();
        let top = &d.rows()[0];
        let tiles = if glyphs {
            " \u{E130}\u{E131}\u{E122}\u{E123}\u{E124}\u{E125}\u{E126}\u{E127}│"
        } else {
            " W r O S │"
        };
        assert!(top.starts_with(tiles), "{top}");
        assert!(top.contains("File"), "{top}");
        assert!(!top.contains("Help"), "{top}");
        assert!(top.ends_with(&format!("{marks} {power}")), "{top}");
    }
}

#[test]
fn status_top_right_shows_conflicts_then_save_then_backup() {
    let (root, _, _) = conflicted("status-top");
    let mut d = Desk::open(root, 120, 35);
    d.app.deck.backup_mark = Some(crate::app::BackupMark::Done);
    d.draw();
    let top = d.rows()[0].clone();
    assert!(top.ends_with("⚠ 1  ✓  ⇅ Power"), "{top}");
    // A failed backup stays in the warning colour until one works.
    d.app.deck.backup_mark = Some(crate::app::BackupMark::Failed);
    d.draw();
    let top = d.rows()[0].clone();
    assert!(top.ends_with("⇅! Power"), "{top}");
    let buf = d.term.backend().buffer();
    let mark = (0..120)
        .rev()
        .find(|&x| buf[(x, 0)].symbol() == "!")
        .unwrap();
    assert_eq!(buf[(mark, 0)].fg, d.app.theme.warn);
    // The console says it in words.
    d.app.linux_console = true;
    d.draw();
    assert!(
        d.rows()[0].contains("1 conflict  saved  backup failed"),
        "{}",
        d.rows()[0]
    );
}

#[test]
fn a_narrow_console_keeps_the_unsaved_warning_longest() {
    let (root, _, _) = conflicted("status-narrow");
    let mut d = Desk::open(root, 80, 24);
    d.app.linux_console = true;
    d.app
        .project
        .nodes
        .iter_mut()
        .find(|n| n.kind != grimoire_core::project::Kind::Category)
        .unwrap()
        .dirty = true;
    d.app.save_state = app::SaveState::Failed("disk full".into());
    d.app.deck.backup_mark = Some(crate::app::BackupMark::Failed);
    d.draw();
    let top = d.rows()[0].clone();
    assert!(top.contains("1 not saved"), "{top}");
}

#[test]
fn focus_mode_hides_the_waiting_save_mark() {
    let mut d = Desk::open(book("status-focus-waiting", true), 120, 35);
    d.key(KeyCode::Tab);
    d.ctrl('d');
    assert!(d.app.focus_mode);
    d.app
        .project
        .nodes
        .iter_mut()
        .find(|n| n.kind != grimoire_core::project::Kind::Category)
        .unwrap()
        .dirty = true;
    d.app.save_state = app::SaveState::Waiting("placeholder".into());
    d.draw();
    assert!(d.status().trim().is_empty(), "{}", d.status());
}

#[test]
fn focus_mode_one_line_keeps_warnings() {
    use crate::battery::{Reading, Step};

    let (root, _, _) = conflicted("status-focus");
    let mut d = Desk::open(root, 120, 35);
    d.key(KeyCode::Tab);
    d.ctrl('d');
    assert!(d.app.focus_mode);
    d.app.project.nodes[d.app.open.unwrap()].dirty = true;
    d.app.save_state = app::SaveState::Failed("disk full".into());
    d.app.deck.gauges.battery = Some(9);
    d.app.deck.backup_mark = Some(crate::app::BackupMark::Failed);
    d.draw();
    assert_eq!(d.status().trim(), "⚠ 1  ● 1");
    assert_eq!(d.app.edit_height, 34);
    assert!(!d.rows()[0].contains("File  Edit"));

    let scene = d.app.open.unwrap();
    d.app.project.nodes[scene].dirty = false;
    d.app.save_state = app::SaveState::Clean;
    d.draw();
    assert_eq!(d.status().trim(), "⚠ 1");
    let copy = d.app.conflicts()[0];
    d.app.project.nodes[copy].copy_of = None;

    let now = Instant::now();
    let reserve = Reading {
        percent: Some(8),
        discharging: true,
        critical: true,
    };
    assert_eq!(d.app.deck.battery.read(reserve, true, now), Step::Save);
    d.draw();
    assert_eq!(
        d.status().trim(),
        "Battery 8%. WrOS saves, locks and sleeps in 30 seconds. Plug in to stay awake."
    );
    assert_eq!(
        d.app.deck.battery.read(Reading::default(), true, now),
        Step::Nothing
    );
    d.draw();
    assert!(d.status().trim().is_empty(), "{}", d.status());
    assert_eq!(d.app.edit_height, 35);
}

#[test]
fn focus_mode_shows_only_the_page() {
    let mut d = Desk::open(book("focus-page", true), 120, 35);
    let prose = "The ferry left at dawn.";
    d.app.editor.set_text(prose);
    d.ctrl('d');
    assert!(d.app.focus_mode);
    assert_eq!(d.app.rect_prose, d.term.backend().buffer().area);
    assert_eq!(d.app.rect_editor.y, 0);
    assert_eq!(d.app.edit_height, 35);
    let rows = d.rows();
    assert_eq!(rows[0].trim(), prose);
    assert!(rows[1..].iter().all(|row| row.trim().is_empty()));
}

// ---- notes beside the scene ------------------------------------------------

fn with_wren(tag: &str) -> Desk {
    let root = book(tag, true);
    fs::write(
        root.join("characters/wren.md"),
        "---\ntitle: Wren\n---\nA courier.\n",
    )
    .unwrap();
    let mut d = Desk::open(root, 120, 35);
    d.key(KeyCode::Tab);
    d.typed("Wren");
    d.key(KeyCode::Left);
    d.ctrl('o');
    assert!(d.app.codex.is_some(), "Ctrl-O on a name opens its note");
    assert!(d.shows("A courier."));
    d
}

#[test]
fn esc_closes_an_open_note_from_the_editor() {
    let mut d = with_wren("note-esc");
    assert_eq!(d.app.focus, Focus::Editor);
    d.key(KeyCode::Esc);
    assert!(d.app.codex.is_none());
    assert!(!d.menu_open(), "the first Esc only closes the note");
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
}

#[test]
fn codex_clicks_follow_the_visible_appearance_rows() {
    let mut d = with_wren("codex-click-scroll");
    let pane = d.app.codex.as_mut().unwrap();
    let scene = d.app.project.nodes[d.app.open.unwrap()].path.clone();
    pane.appears = (0..30)
        .map(|i| grimoire_core::codex::Appearance {
            scene: scene.clone(),
            place: format!("Appearance {i}"),
            count: 1,
        })
        .collect();
    pane.sel = 25;
    d.draw();
    click(&mut d, "A courier.");
    click(&mut d, "Appears in 30 scenes");
    assert_eq!(d.app.codex.as_ref().unwrap().sel, 25);
    let (x, y) = at(&d, "Appears in 30 scenes");
    let first = d
        .app
        .codex
        .as_ref()
        .unwrap()
        .appearances_layout(d.app.rect_codex)
        .1
        .start;
    assert!(first > 0);
    d.app.on_click(x, y + 1);
    assert_eq!(d.app.codex.as_ref().unwrap().sel, first);
}

#[test]
fn name_fixes_can_be_undone_across_open_and_closed_scenes() {
    use grimoire_core::search::{Drift, Name};
    let root = book("name-fix-undo", true);
    let first = first_scene(&root);
    let second = first.with_file_name("02-Second.md");
    fs::write(&first, "Wrenn's coat was wet.").unwrap();
    fs::write(&second, "Wrenn left before dawn.").unwrap();
    let mut d = Desk::open(root, 120, 35);
    d.app.focus = Focus::Editor;
    d.app.overlay = Overlay::Names {
        drifts: vec![Drift {
            variant: "Wrenn".into(),
            name: Name {
                name: "Wren".into(),
                section: "Characters".into(),
            },
            hits: vec![],
        }],
        sel: 0,
    };
    d.key(KeyCode::Char('f'));
    assert_eq!(d.app.editor.text().trim(), "Wren's coat was wet.");
    assert_eq!(
        fs::read_to_string(&second).unwrap().trim(),
        "Wren left before dawn."
    );
    d.ctrl('z');
    assert_eq!(d.app.editor.text().trim(), "Wrenn's coat was wet.");
    assert_eq!(
        fs::read_to_string(&second).unwrap().trim(),
        "Wrenn left before dawn."
    );
}

#[test]
fn cr264_4974106422_a_cancelled_name_fix_keeps_its_row() {
    use grimoire_core::search::{Drift, Name};
    let root = book("name-fix-cancelled", true);
    let first = first_scene(&root);
    let second = first.with_file_name("02-Second.md");
    fs::write(&first, "Wrenn's coat was wet.").unwrap();
    fs::write(&second, "Wrenn left before dawn.").unwrap();
    // A file where the second scene's history folder goes stops the fix.
    let blocker = root
        .join(".grimoire/history")
        .join(second.strip_prefix(&root).unwrap().with_extension(""));
    fs::create_dir_all(blocker.parent().unwrap()).unwrap();
    fs::write(&blocker, "blocker").unwrap();
    let mut d = Desk::open(root, 120, 35);
    d.app.focus = Focus::Editor;
    d.app.overlay = Overlay::Names {
        drifts: vec![Drift {
            variant: "Wrenn".into(),
            name: Name {
                name: "Wren".into(),
                section: "Characters".into(),
            },
            hits: vec![],
        }],
        sel: 0,
    };
    d.key(KeyCode::Char('f'));
    assert!(d.app.msg.contains("replace cancelled"), "{}", d.app.msg);
    let Overlay::Names { drifts, sel } = &d.app.overlay else {
        panic!("Check names closed after a cancelled fix");
    };
    assert_eq!((drifts.len(), *sel), (1, 0));
    assert_eq!(
        fs::read_to_string(&second).unwrap().trim(),
        "Wrenn left before dawn."
    );
}

#[test]
fn name_and_session_lists_keep_a_far_selection_on_screen() {
    use grimoire_core::search::{Drift, Name};
    use grimoire_core::sessions::{Change, ChangeKind, Session};
    let mut d = Desk::open(book("overlay-scroll", true), 120, 24);
    d.app.overlay = Overlay::Names {
        drifts: (0..40)
            .map(|i| Drift {
                variant: format!("Variant {i}"),
                name: Name {
                    name: "Wren".into(),
                    section: "Characters".into(),
                },
                hits: vec![],
            })
            .collect(),
        sel: 39,
    };
    d.draw();
    assert!(d.shows("▸ Variant 39"));
    d.app.overlay = Overlay::Sessions {
        list: vec![Session {
            hash: "test".into(),
            when: chrono::Local::now(),
            label: "An editing session".into(),
        }],
        sel: 0,
        pending: None,
        backup: String::new(),
        changes: Some((
            0,
            (0..40)
                .map(|i| Change {
                    title: format!("Scene {i}"),
                    path: format!("scene-{i}.md").into(),
                    kind: ChangeKind::Modified,
                    words_before: 10,
                    words_after: 15,
                })
                .collect(),
            39,
        )),
    };
    d.draw();
    assert!(d.shows("▸ Scene 39"), "{}", d.screen());
}

#[test]
fn ctrl_o_again_puts_the_note_away() {
    let mut d = with_wren("note-toggle");
    d.ctrl('o');
    assert!(d.app.codex.is_none());
}

// ---- focus mode ------------------------------------------------------------

#[test]
fn focus_mode_hides_the_panes_and_comes_back() {
    let mut d = Desk::open(book("focus", true), 120, 35);
    assert!(d.shows("Manuscript"), "the tree is up");
    d.key(KeyCode::Tab);
    d.ctrl('d');
    assert!(d.app.focus_mode);
    assert!(!d.shows("Manuscript"), "the tree is hidden");
    assert!(!d.shows("clearing"), "so is the clearing");
    // Tab can't reach what isn't there.
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Editor);
    // Esc still opens the menu, and closing it goes back to focus mode.
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
    d.key(KeyCode::Esc);
    assert!(d.app.focus_mode);
    d.ctrl('d');
    assert!(!d.app.focus_mode);
    assert!(d.shows("Manuscript"));
}

// ---- a new book --------------------------------------------------------------

#[test]
fn a_book_never_opened_starts_on_its_guide() {
    let d = Desk::open(book("guide", false), 120, 35);
    let open = d.app.open.expect("something is open");
    assert_eq!(d.app.project.nodes[open].area, project::Area::Format);
    assert!(d.status().contains("a new project"), "{}", d.status());
}

#[test]
fn a_book_opened_before_starts_on_its_first_scene() {
    let d = Desk::open(book("no-guide", true), 120, 35);
    let open = d.app.open.expect("something is open");
    assert_eq!(d.app.project.nodes[open].title, "Scene One");
}

#[test]
fn an_empty_scene_says_how_to_start() {
    let d = Desk::open(book("cue", true), 120, 35);
    assert!(d.shows("Tab or click to write"), "cue on an empty scene");
}

#[test]
fn a_blank_book_opens_without_metadata_and_shows_how_to_start() {
    let root = std::env::temp_dir().join(format!("Blank Book {}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("manuscript")).unwrap();
    assert!(books::is_book(&root));
    let (resolved, msg) = resolve_project(Some(root.clone())).unwrap();
    assert!(msg.is_none());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    let mut d = Desk::open(resolved, 80, 24);
    assert_eq!(d.app.project.meta.title, books::title_of_folder(&root));
    assert!(d.app.project.meta_unreadable.is_none());
    assert!(d.app.open.is_none());
    assert!(d.shows("Project › New scene…"), "{}", d.rows().join("\n"));
    assert!(!root.join("novel.toml").exists());
    d.menu(&["Project", "New scene…"]);
    d.typed("Opening");
    d.key(KeyCode::Enter);
    let scene = &d.app.project.nodes[d.app.open.expect("the first scene opens")];
    assert_eq!(
        scene.path,
        d.app.project.root.join("manuscript/01-Opening.md")
    );
    assert!(scene.body.is_empty());
}

// ---- notes in the prose ----------------------------------------------------

#[test]
fn notes_and_tks_are_left_out_of_the_count() {
    let root = book("notes-count", true);
    let scene = first_scene(&root);
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(
        &scene,
        format!("{text}One two %% three four %% five TK six.\n"),
    )
    .unwrap();
    let d = Desk::open(root, 120, 35);
    assert_eq!(d.app.project.total_words(), 4);
}

// ---- recovered words ---------------------------------------------------------

#[test]
fn letters_never_decide_what_happens_to_recovered_words() {
    let root = book("recover", true);
    let scene = first_scene(&root);
    recovery::keep(
        &root,
        &scene,
        "---\ntitle: Scene One\n---\nWords from before.\n",
    )
    .unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    assert!(matches!(d.app.overlay, Overlay::Recover { .. }));
    for c in ['n', 'N', 'y', 'q', 'x'] {
        d.key(KeyCode::Char(c));
        assert!(
            matches!(d.app.overlay, Overlay::Recover { .. }),
            "{c} must not decide"
        );
    }
    let project = Project::load(&root).unwrap();
    assert_eq!(recovery::pending(&project).len(), 1, "still recoverable");
    // Enter on the first choice restores them.
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::None);
    let saved = fs::read_to_string(&scene).unwrap();
    assert!(saved.contains("Words from before."), "{saved}");
}

#[test]
fn deciding_later_keeps_the_recovered_words() {
    let root = book("recover-later", true);
    let scene = first_scene(&root);
    recovery::keep(&root, &scene, "---\ntitle: Scene One\n---\nLater words.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    let project = Project::load(&root).unwrap();
    assert_eq!(recovery::pending(&project).len(), 1);
}

#[test]
fn recovered_words_left_for_later_outlive_an_edit_to_that_scene() {
    let root = book("recover-later-edit", true);
    let scene = first_scene(&root);
    recovery::keep(&root, &scene, "---\ntitle: Scene One\n---\nLater words.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Esc);
    d.app.focus = d.app.editor_focus();
    for c in "Typo fixed. ".chars() {
        d.key(KeyCode::Char(c));
    }
    assert!(d.app.commit_saves());
    let saved = fs::read_to_string(&scene).unwrap();
    assert!(saved.contains("Typo fixed."));

    // Next time they're offered again, and restoring them settles the matter.
    let mut d = Desk::open(root.clone(), 120, 35);
    assert!(matches!(&d.app.overlay, Overlay::Recover { items, .. } if items.len() == 1));
    d.key(KeyCode::Enter);
    assert!(fs::read_to_string(&scene).unwrap().contains("Later words."));
    assert!(recovery::pending(&Project::load(&root).unwrap()).is_empty());
}

#[test]
fn restoring_two_recovered_copies_keeps_the_older_one_in_history() {
    let root = book("recover-two", true);
    let scene = first_scene(&root);
    recovery::keep(&root, &scene, "First crash.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Esc);
    std::thread::sleep(std::time::Duration::from_millis(20));
    recovery::keep(&root, &scene, "Second crash.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    assert!(matches!(&d.app.overlay, Overlay::Recover { items, .. } if items.len() == 2));
    d.key(KeyCode::Enter);
    assert!(
        fs::read_to_string(&scene)
            .unwrap()
            .contains("Second crash.")
    );
    assert!(
        grimoire_core::history::versions(&root, &scene)
            .iter()
            .any(|v| v.text.contains("First crash."))
    );
    assert!(recovery::pending(&Project::load(&root).unwrap()).is_empty());
}

#[test]
fn older_recovered_words_outlive_a_scene_that_goes_while_they_are_offered() {
    let root = book("recover-scene-gone", true);
    let scene = first_scene(&root);
    recovery::keep(&root, &scene, "First crash.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Esc);
    std::thread::sleep(std::time::Duration::from_millis(20));
    recovery::keep(&root, &scene, "Second crash.\n").unwrap();
    // The one under the scene's own name, which a save of the scene clears, is the older.
    let project = Project::load(&root).unwrap();
    let listed = recovery::pending(&project);
    let own = listed.iter().find(|item| !item.set_aside).unwrap();
    fs::File::options()
        .write(true)
        .open(&own.file)
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    fs::remove_file(&scene).unwrap();
    d.key(KeyCode::Enter);
    let mut words: Vec<_> = grimoire_core::history::versions(&root, &scene)
        .into_iter()
        .map(|v| v.text)
        .collect();
    words.extend(fs::read_to_string(&scene));
    if let Ok(project) = Project::load(&root) {
        words.extend(recovery::pending(&project).into_iter().map(|i| i.text));
    }
    let words = words.join("\n");
    assert!(words.contains("First crash."), "{words}");
    assert!(words.contains("Second crash."), "{words}");
}

#[test]
fn a_recovered_copy_that_cannot_go_into_history_is_not_lost() {
    let root = book("recover-no-history", true);
    let scene = first_scene(&root);
    recovery::keep(&root, &scene, "First crash.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Esc);
    std::thread::sleep(std::time::Duration::from_millis(20));
    recovery::keep(&root, &scene, "Second crash.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    // A plain file where the history folder goes: nothing can be kept there.
    let _ = fs::remove_dir_all(root.join(".grimoire/history"));
    fs::write(root.join(".grimoire/history"), "in the way").unwrap();
    let before = fs::read_to_string(&scene).unwrap();
    d.key(KeyCode::Enter);

    // Neither can the saved version, so nothing replaces it, and both copies wait.
    assert_eq!(fs::read_to_string(&scene).unwrap(), before);
    let left = recovery::pending(&Project::load(&root).unwrap());
    let texts: Vec<_> = left.iter().map(|item| item.text.trim()).collect();
    assert_eq!(texts, ["Second crash.", "First crash."]);
    assert!(left.iter().all(|item| item.set_aside));
    assert!(d.app.msg.contains("left in recovery"), "{}", d.app.msg);
}

#[test]
fn restoring_words_keeps_those_another_window_kept_since() {
    let root = book("recover-unlisted", true);
    let scene = first_scene(&root);
    recovery::keep(&root, &scene, "Listed.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    recovery::keep(&root, &scene, "From another window.\n").unwrap();
    d.key(KeyCode::Enter);
    assert!(fs::read_to_string(&scene).unwrap().contains("Listed."));
    let left = recovery::pending(&Project::load(&root).unwrap());
    let texts: Vec<_> = left.iter().map(|item| item.text.trim()).collect();
    assert_eq!(texts, ["From another window."]);
    assert!(left[0].set_aside);
}

#[cfg(target_os = "linux")]
#[test]
fn a_save_that_was_cut_off_is_mentioned_when_the_project_opens_where_it_was_left() {
    let root = book("cut-off-save", true);
    let scene = first_scene(&root);
    let record = grimoire_core::resume::Resume {
        scene: grimoire_core::resume::relative(&root, &scene),
        line: 0,
        column: 0,
        machine: "elsewhere".into(),
        when: chrono::Local::now(),
    };
    grimoire_core::resume::write(&root, &record, "Scene One", "").unwrap();
    let name = scene.file_name().unwrap().to_str().unwrap();
    let left = scene.with_file_name(format!(".~lock.{name}.4999991.tmp"));
    fs::write(&left, "What the crash left.").unwrap();
    let d = Desk::open(root.clone(), 120, 35);
    assert!(d.app.msg.contains("a save was cut off"), "{}", d.app.msg);
    assert!(d.app.msg.contains("resuming"), "{}", d.app.msg);
    assert!(!left.exists());
    assert!(
        grimoire_core::history::versions(&root, &scene)
            .iter()
            .any(|v| v.text == "What the crash left.")
    );

    // A warning about another scene doesn't take its place.
    fs::write(&left, "What the next crash left.").unwrap();
    let locked = scene.with_file_name("09-Locked.md");
    fs::write(&locked, "Not readable.").unwrap();
    let lock = |mode| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
    };
    lock(0o000);
    let d = Desk::open(root.clone(), 120, 35);
    lock(0o644);
    assert!(d.app.msg.contains("a save was cut off"), "{}", d.app.msg);
    assert!(
        d.app.msg.contains("can't be read right now"),
        "{}",
        d.app.msg
    );
}

#[test]
fn words_that_can_neither_come_back_nor_be_set_aside_come_with_a_warning() {
    let root = book("recover-stuck", true);
    let scene = first_scene(&root);
    recovery::keep(&root, &scene, "Unsaved.\n").unwrap();
    let mut d = Desk::open(root.clone(), 120, 35);
    // Plain files where the history goes, and where words wait to be decided about.
    let _ = fs::remove_dir_all(root.join(".grimoire/history"));
    fs::write(root.join(".grimoire/history"), "in the way").unwrap();
    fs::write(root.join(".grimoire/recovery/.set-aside"), "in the way").unwrap();
    let before = fs::read_to_string(&scene).unwrap();
    d.key(KeyCode::Enter);
    assert_eq!(fs::read_to_string(&scene).unwrap(), before);
    assert_eq!(
        recovery::pending(&Project::load(&root).unwrap())[0].text,
        "Unsaved.\n"
    );
    assert!(d.app.msg.contains("nothing was restored"), "{}", d.app.msg);
    assert!(d.app.msg.contains("before you edit"), "{}", d.app.msg);
}

// ---- lists ------------------------------------------------------------------

#[test]
fn moving_through_themes_previews_each_and_esc_puts_yours_back() {
    let mut d = Desk::open(book("themes", true), 120, 35);
    let mine = d.app.theme.name.clone();
    d.key(KeyCode::F(9));
    assert!(matches!(d.app.overlay, Overlay::Themes { .. }));
    d.key(KeyCode::Down);
    assert_ne!(d.app.theme.name, mine, "the next theme shows at once");
    d.key(KeyCode::Char('k'));
    assert_eq!(d.app.theme.name, mine);
    d.key(KeyCode::Up);
    assert_ne!(d.app.theme.name, mine, "and it goes round the list");
    d.key(KeyCode::Esc);
    assert_eq!(d.app.theme.name, mine);
}

// ---- themes ---------------------------------------------------------------

fn fg_colours_in_row(d: &Desk, y: u16) -> Vec<ratatui::style::Color> {
    let buf = d.term.backend().buffer();
    let mut v: Vec<ratatui::style::Color> = (0..buf.area.width).map(|x| buf[(x, y)].fg).collect();
    v.sort_by_key(|c| format!("{c:?}"));
    v.dedup();
    v
}

#[test]
fn the_rainbow_theme_paints_its_accent_as_a_spectrum() {
    let mut d = Desk::open(book("rainbow", true), 120, 35);
    d.app.theme = theme::presets()
        .into_iter()
        .find(|t| t.is_rainbow())
        .unwrap();
    d.draw();
    let accent = d.app.theme.accent;
    let buf = d.term.backend().buffer();
    let flat = (0..buf.area.height)
        .flat_map(|y| (0..buf.area.width).map(move |x| (x, y)))
        .filter(|&(x, y)| buf[(x, y)].fg == accent || buf[(x, y)].bg == accent)
        .count();
    assert_eq!(flat, 0, "no cell is left in the flat accent");
    // The focused tree's top border runs through several hues.
    assert!(
        fg_colours_in_row(&d, 1).len() >= 5,
        "the border is one colour"
    );
}

#[test]
fn a_flat_theme_keeps_its_accent() {
    let d = Desk::open(book("flat-accent", true), 120, 35);
    let accent = d.app.theme.accent;
    let buf = d.term.backend().buffer();
    assert_eq!(buf[(0, 1)].fg, accent, "the focused border is the accent");
}

#[test]
fn the_theme_picker_scrolls_on_a_short_terminal() {
    let mut d = Desk::open(book("picker", true), 80, 24);
    d.key(KeyCode::F(9));
    assert!(matches!(d.app.overlay, Overlay::Themes { .. }));
    assert!(d.shows("Grimoire"), "starts at the top");
    assert!(d.shows("↓ more"));
    // Up from the first wraps to the last: Custom…, with Rainbow above it.
    d.key(KeyCode::Up);
    assert!(d.shows("Custom…"), "the last row scrolled into view");
    assert!(d.shows("Rainbow"));
    assert!(d.shows("↑ more"));
    assert_eq!(d.app.theme.name, "Custom", "previewing the custom slot");
    d.key(KeyCode::Up);
    assert_eq!(d.app.theme.name, "Rainbow", "previewed as you move");
    d.key(KeyCode::Esc);
    assert_eq!(d.app.theme.name, "Grimoire", "Esc puts the old theme back");
}

// ---- the book at the top of the tree, and where focus mode is ----------------

#[test]
fn a_tall_tree_starts_at_the_top_and_clicks_still_land() {
    let mut d = Desk::open(book("art-tall", true), 120, 42);
    assert!(!d.shows("┴───"), "no spellbook (rc13)");
    let rows = d.rows();
    let novel = rows
        .iter()
        .position(|r| r.contains("Project Format"))
        .unwrap();
    assert_eq!(novel, 2, "under the bar and the outline's border");
    // Clicking Scene Two's row opens Scene Two, not whatever is a book's
    // height further down the list.
    let left = |r: &String| r.chars().take(30).collect::<String>();
    let y = rows
        .iter()
        .position(|r| left(r).contains("Scene Two"))
        .unwrap() as u16;
    let x = rows[y as usize].chars().position(|c| c == 'S').unwrap() as u16;
    d.app.on_click(x, y);
    d.draw();
    let open = d.app.open.map(|i| d.app.project.nodes[i].title.clone());
    assert_eq!(open.as_deref(), Some("Scene Two"));
}

#[test]
fn a_short_tree_keeps_its_rows_and_skips_the_book() {
    let d = Desk::open(book("art-short", true), 80, 24);
    assert!(!d.shows("┴───"), "no book on a short terminal");
    assert!(
        d.rows()[2].contains("Project Format"),
        "the tree starts at the top, under the bar"
    );
}

#[test]
fn focus_mode_is_named_where_it_can_be_used() {
    let mut d = Desk::open(book("focus-hint", true), 140, 42);
    assert!(
        d.shows("F2 timer · ^D focus mode"),
        "the idle timer says where focus mode is"
    );
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Editor);
    // Running, the timer is "writing", so "focus" only ever means focus mode.
    d.key(KeyCode::F(2));
    assert!(d.shows("writing · "), "timer label while running");
    assert!(!d.rows().iter().any(|r| r.contains("┌ focus ·")));
}

#[test]
fn the_music_view_lists_player_and_source_and_there_is_no_music_pane() {
    let (mut d, _rx) = music_desk("music-view");
    assert!(!d.shows("♪ "), "no music pane under the clearing");
    focus_on(&mut d, Focus::Clearing);
    d.key(KeyCode::Left);
    assert_eq!(d.app.pane_mode, scene::Mode::Music);
    assert!(d.shows("♪ YouTube Music · F7"), "{}", d.rows().join("\n"));
    assert!(d.shows("› Open player · F7"));
    assert!(d.shows("Source · YouTube Music…"));
    assert!(!d.shows("Sign in to"), "YouTube Music needs no sign-in");
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::Player { .. }));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Down);
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::Sources { .. }));
}

#[test]
fn showing_the_music_view_wakes_the_music() {
    let mut d = Desk::open(book("music-wakes", true), 140, 42);
    assert!(!d.app.music.is_awake(), "a new desk starts no player");
    d.app.music = music::Music::dormant(music::Config {
        source: music::Source::Jellyfin,
        ..music::Config::default()
    });
    d.app.pane_mode = scene::Mode::Music;
    d.draw();
    assert!(d.app.music.is_awake());
}

#[test]
fn jellyfin_is_signed_in_and_out_from_the_music_view() {
    let mut d = Desk::open(book("music-signin", true), 140, 42);
    d.app.music = music::Music::dormant(music::Config {
        source: music::Source::Jellyfin,
        ..music::Config::default()
    });
    focus_on(&mut d, Focus::Clearing);
    d.app.pane_mode = scene::Mode::Music;
    d.draw();
    assert!(d.shows("Sign in to Jellyfin…"), "{}", d.rows().join("\n"));
    d.keys(&[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
    assert_eq!(
        d.app.deck.shell.nav.current(),
        crate::app::shell::Route::MusicServerForm
    );
    // Signed in, the row offers the way out (the sign-out itself is in shell_ui_tests,
    // where the music settings file is the test's own).
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    d.app.music.server_ready = true;
    d.draw();
    assert!(d.shows("Sign out of Jellyfin"));
}

#[test]
fn a_narrow_column_still_names_the_music_view() {
    let mut d = Desk::open(book("music-narrow", true), 80, 24);
    d.app.pane_mode = scene::Mode::Music;
    d.draw();
    assert!(d.shows("◂ music · · ● ▸"), "{}", d.rows().join("\n"));
    assert!(d.shows("Open player · F7"));
}

// ---- spelling: click a misspelt word ----------------------------------------

/// A book whose first scene reads `body`, open on it with the dictionary
/// loaded (tests start no background work, so it's built here).
fn spelling_desk(tag: &str, body: &str) -> Desk {
    let root = book(tag, true);
    let scene = first_scene(&root);
    let text = fs::read_to_string(&scene).unwrap();
    let front_end = text.find("\n---\n").map(|i| i + 5).unwrap_or(0);
    fs::write(&scene, format!("{}\n{body}\n", &text[..front_end])).unwrap();
    let mut d = Desk::open(root, 120, 35);
    d.app.load_speller_now();
    d.draw();
    d
}

/// Where `needle` is on screen, (x, y), searching right of the tree.
fn at(d: &Desk, needle: &str) -> (u16, u16) {
    for (y, r) in d.rows().iter().enumerate() {
        let chars: Vec<char> = r.chars().collect();
        let n: Vec<char> = needle.chars().collect();
        for x in 31..chars.len().saturating_sub(n.len()) {
            if chars[x..x + n.len()] == n[..] {
                return (x as u16, y as u16);
            }
        }
    }
    panic!("{needle:?} not on screen:\n{}", d.rows().join("\n"));
}

fn click(d: &mut Desk, needle: &str) {
    let (x, y) = at(d, needle);
    d.app.on_click(x + 1, y);
    d.draw();
}

fn popup_open(d: &Desk) -> bool {
    matches!(d.app.overlay, Overlay::Spelling { inline: true, .. })
}

fn scene_text(d: &Desk) -> String {
    d.app.editor.text()
}

#[test]
fn the_linux_console_marks_words_without_underline_colours_it_would_misread() {
    use ratatui::style::Color;
    let mut d = spelling_desk("spell-console", "Teh cat sat after the word.");
    let cell = |d: &Desk, needle: &str| {
        let (x, y) = at(d, needle);
        d.term.backend().buffer()[(x, y)].clone()
    };
    // A desktop terminal draws a coloured underline.
    let word = cell(&d, "Teh cat");
    assert!(word.modifier.contains(Modifier::UNDERLINED));
    assert_eq!(word.underline_color, d.app.theme.warn);
    // The Linux console reads ESC[58;...m as faint, blink and font switches that
    // stick to everything after the word: there the mark is a plain underline in colour.
    d.app.linux_console = true;
    let stored = crate::theme::to_config(&d.app.theme);
    let ansi = d.app.theme.for_console();
    d.draw();
    let word = cell(&d, "Teh cat");
    assert!(word.modifier.contains(Modifier::UNDERLINED));
    assert_eq!(word.fg, ansi.warn);
    let buffer = d.term.backend().buffer();
    assert!(
        buffer
            .content()
            .iter()
            .all(|c| c.underline_color == Color::Reset)
    );
    let after = cell(&d, "cat sat");
    assert_eq!(after.fg, ansi.text);
    assert!(!after.modifier.contains(Modifier::UNDERLINED));
    assert_eq!(crate::theme::to_config(&d.app.theme), stored);
}

/// What the Linux console makes of a background: it keeps only the top bit of each
/// channel (rgb_background in drivers/tty/vt/vt.c), so 0 is black.
fn console_background(c: ratatui::style::Color) -> u8 {
    use ratatui::style::Color;
    match c {
        Color::Rgb(r, g, b) => (r >> 7) << 2 | (g >> 7) << 1 | (b >> 7),
        Color::Reset | Color::Black => 0,
        _ => 1, // a named colour is drawn as itself
    }
}

fn lit_on_the_console(d: &Desk, r: ratatui::layout::Rect) -> bool {
    let buffer = d.term.backend().buffer();
    (r.y..r.y + r.height)
        .any(|y| (r.x..r.x + r.width).any(|x| console_background(buffer[(x, y)].bg) != 0))
}

#[test]
fn the_linux_console_shows_which_sidebar_row_and_which_words_are_selected() {
    // The theme's dark selection grey came out black there, so the highlighted
    // manuscript row and a Shift+arrow selection looked like everything else.
    let mut d = spelling_desk("selection-console", "Some words to select.");
    d.app.linux_console = true;
    d.app.focus = Focus::Tree;
    d.draw();
    assert!(
        lit_on_the_console(&d, d.app.rect_tree),
        "the sidebar row shows"
    );
    d.app.focus = d.app.editor_focus();
    d.app.select_all();
    d.draw();
    assert!(
        lit_on_the_console(&d, d.app.rect_editor),
        "the selected words show"
    );
}

#[test]
fn clicking_a_misspelt_word_offers_its_fixes_and_one_undo_takes_one_back() {
    let mut d = spelling_desk("spell-fix", "Teh cat sat.");
    click(&mut d, "Teh cat");
    assert!(popup_open(&d), "the popup opens on the word");
    assert!(d.shows("“Teh”"));
    assert!(d.shows("Always ignore — every project"));
    // "The", in the word's own capitalisation, is on offer; clicking it fixes.
    click(&mut d, "The ");
    assert!(!popup_open(&d));
    assert!(
        scene_text(&d).contains("The cat sat."),
        "{}",
        scene_text(&d)
    );
    let i = d.app.open.unwrap();
    assert!(d.app.project.nodes[i].dirty, "autosave sees the change");
    d.ctrl('z');
    assert!(
        scene_text(&d).contains("Teh cat sat."),
        "one undo takes it back"
    );
}

#[test]
fn right_click_opens_the_same_popup() {
    let mut d = spelling_desk("spell-right", "Teh cat sat.");
    let (x, y) = at(&d, "Teh cat");
    d.app.on_right_click(x + 1, y);
    d.draw();
    assert!(popup_open(&d));
}

#[test]
fn always_ignore_in_this_book_writes_its_list_and_lifts_the_underline() {
    let mut d = spelling_desk("spell-book", "Qwyrk waits.");
    let (x, y) = at(&d, "Qwyrk");
    assert!(
        d.term.backend().buffer()[(x, y)]
            .modifier
            .contains(Modifier::UNDERLINED),
        "underlined to begin with"
    );
    click(&mut d, "Qwyrk");
    click(&mut d, "Always ignore — this project");
    let list = fs::read_to_string(d.root.join("dictionary.txt")).unwrap_or_default();
    assert!(list.lines().any(|l| l == "Qwyrk"), "{list}");
    d.key(KeyCode::End); // off the word, so it would be underlined again
    let (x, y) = at(&d, "Qwyrk");
    assert!(
        !d.term.backend().buffer()[(x, y)]
            .modifier
            .contains(Modifier::UNDERLINED),
        "no longer underlined"
    );
}

#[test]
fn the_every_book_list_is_kept_and_read_by_the_next_launch() {
    let dir = std::env::temp_dir().join(format!("grimoire-ui-userdict-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let list = dir.join("dictionary.txt");
    let mut d = spelling_desk("spell-user", "Zorblat waits.");
    d.app.user_dict = Some(list.clone());
    click(&mut d, "Zorblat");
    click(&mut d, "Always ignore — every project");
    assert!(spell::words_in(&list).contains(&"Zorblat".to_string()));
    // A fresh app — another book, even — accepts it once it reads the list.
    let mut other = spelling_desk("spell-user-2", "Zorblat returns.");
    let line = other
        .app
        .editor
        .lines
        .iter()
        .position(|l| l.contains("Zorblat"))
        .unwrap();
    assert!(
        !other.app.misspellings(line).is_empty(),
        "without the list it's a misspelling"
    );
    other.app.user_dict = Some(list.clone());
    other.app.load_speller_now();
    assert!(
        other.app.misspellings(line).is_empty(),
        "accepted in every book"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_letter_closes_the_popup_and_is_typed() {
    let mut d = spelling_desk("spell-type", "Teh cat sat.");
    click(&mut d, "Teh cat");
    assert!(popup_open(&d));
    d.key(KeyCode::Char('x'));
    assert!(!popup_open(&d), "typing puts the popup away");
    assert!(
        scene_text(&d).contains('x'),
        "and the letter lands in the prose"
    );
}

#[test]
fn clicking_a_correct_word_or_a_note_opens_nothing() {
    let mut d = spelling_desk("spell-none", "%% Teh %% the cat sat.");
    click(&mut d, "cat sat");
    assert!(!popup_open(&d), "a correct word just places the caret");
    click(&mut d, "Teh");
    assert!(!popup_open(&d), "notes aren't prose to correct");
}

#[test]
fn f8_offers_the_same_ways_to_ignore() {
    let mut d = spelling_desk("spell-f8", "Teh cat sat.");
    d.key(KeyCode::Tab);
    d.key(KeyCode::F(8));
    assert!(matches!(
        d.app.overlay,
        Overlay::Spelling { inline: false, .. }
    ));
    assert!(d.shows("Ignore for now"));
    assert!(d.shows("Always ignore — this project"));
    assert!(d.shows("Always ignore — every project"));
}

/// Not a test: `GRIMOIRE_SCENE_DUMP=<file> cargo test dump_pomodoro -- --ignored`
/// writes every theme's Pomodoro (idle, midday, night) as JSON cells with
/// their colours, for rendering a contact sheet to look at.
#[test]
#[ignore]
fn dump_pomodoro_previews() {
    let Ok(out) = std::env::var("GRIMOIRE_SCENE_DUMP") else {
        return;
    };
    let frame: u64 = std::env::var("GRIMOIRE_SCENE_FRAME")
        .ok()
        .and_then(|f| f.parse().ok())
        .unwrap_or(0);
    let hex = |c: ratatui::style::Color| match c {
        ratatui::style::Color::Rgb(r, g, b) => format!("{r:02x}{g:02x}{b:02x}"),
        _ => "ffffff".into(),
    };
    let mut themes = Vec::new();
    for t in theme::presets() {
        let mut shots = Vec::new();
        for (label, phase, p) in [
            ("idle", scene::Phase::Idle, 0.0),
            ("writing", scene::Phase::Focus, 0.42),
            ("break", scene::Phase::Break, 0.55),
        ] {
            let g = scene::render(scene::Scenery::for_theme(&t.name), phase, p, false, frame);
            let night = phase == scene::Phase::Break;
            let rows: Vec<Vec<(String, String)>> = g
                .iter()
                .enumerate()
                .map(|(y, row)| {
                    row.iter()
                        .enumerate()
                        .map(|(x, &(ch, ink))| {
                            let mut c = ui::scene_colour(ink, &t, night);
                            if t.is_rainbow() && c == t.accent {
                                c = theme::hue(x as f32 * 3.0 + y as f32 * 7.0);
                            }
                            (ch.to_string(), hex(c))
                        })
                        .collect()
                })
                .collect();
            shots.push(serde_json::json!({ "label": label, "rows": rows }));
        }
        themes.push(serde_json::json!({ "name": t.name, "border": hex(t.border), "shots": shots }));
    }
    fs::write(out, serde_json::to_string(&themes).unwrap()).unwrap();
}

// ---- the Pomodoro and the Visualizer ---------------------------------------

#[test]
fn every_theme_draws_its_own_pomodoro_through_the_real_desk() {
    let mut d = Desk::open(book("pomodoro-worlds", true), 140, 42);
    let mut seen: Vec<Vec<String>> = Vec::new();
    for t in theme::presets() {
        d.app.theme = t.clone();
        d.app.pomo.reset();
        d.draw();
        let pane = |d: &Desk| -> Vec<String> {
            let r = d.app.rect_scene;
            let rows = d.rows();
            (r.y..r.y + r.height)
                .map(|y| {
                    rows[y as usize]
                        .chars()
                        .skip(r.x as usize)
                        .take(r.width as usize)
                        .collect()
                })
                .collect()
        };
        let idle = pane(&d);
        assert!(
            !seen.contains(&idle),
            "{} looks like another theme's world",
            t.name
        );
        seen.push(idle);
        // Running, and on to night, across a spread of frames: no panics, and
        // the title keeps its words.
        d.key(KeyCode::F(2));
        for f in (0..300).step_by(37) {
            d.app.frame = f;
            d.draw();
        }
        assert!(d.shows("writing · "), "{}", t.name);
        d.app.pomo.phase = scene::Phase::Break;
        for f in (0..300).step_by(41) {
            d.app.frame = f;
            d.draw();
        }
        assert!(d.shows("break · "), "{}", t.name);
    }
}

#[test]
fn the_pane_goes_round_pomodoro_visualizer_and_music() {
    let mut d = Desk::open(book("three-views", true), 140, 42);
    assert!(
        d.shows("◂ pomodoro ● · · ▸"),
        "the switcher: {}",
        d.rows().join("\n")
    );
    assert_eq!(d.app.pane_mode, scene::Mode::Pomodoro);
    for _ in 0..6 {
        if d.app.focus == Focus::Clearing {
            break;
        }
        d.key(KeyCode::Tab);
    }
    assert_eq!(d.app.focus, Focus::Clearing);
    d.key(KeyCode::Right);
    assert_eq!(d.app.pane_mode, scene::Mode::Visualizer);
    d.key(KeyCode::Right);
    assert_eq!(d.app.pane_mode, scene::Mode::Music);
    d.key(KeyCode::Right);
    assert_eq!(
        d.app.pane_mode,
        scene::Mode::Pomodoro,
        "three views, round and back"
    );
    d.key(KeyCode::Left);
    assert_eq!(d.app.pane_mode, scene::Mode::Music);
    for word in ["garden", "clearing", "spectrum"] {
        assert!(!d.shows(word), "{word} is still on screen");
    }
}

// ---- the Visualizer names the song -------------------------------------------

/// The left column's text (the tree, then the timer/visualizer pane).
fn left_column(d: &Desk) -> Vec<String> {
    d.rows()
        .iter()
        .map(|r| r.chars().take(crate::ui::LEFT_W as usize).collect())
        .collect()
}

fn playing_a_long_song(d: &mut Desk) {
    d.app.music.state = crate::music::State::Playing(crate::music::Track {
        title: "An Extraordinarily Long Song Title That Keeps On Going".into(),
        artist: "Somebody With A Long Name".into(),
        progress: 40.0,
        duration: 200.0,
        playing: true,
    });
    d.app.pane_mode = crate::scene::Mode::Visualizer;
    d.draw();
}

#[test]
fn the_visualizer_names_the_song_truncated_to_the_pane() {
    // Grimoire writes the song along the bottom; Nord puts it in the title.
    for name in ["Grimoire", "Nord"] {
        let mut d = Desk::open(book(&format!("viz-song-{}", name.len()), true), 120, 42);
        d.app.theme = theme::presets()
            .into_iter()
            .find(|t| t.name == name)
            .unwrap();
        playing_a_long_song(&mut d);
        let col = left_column(&d);
        let row = col
            .iter()
            .find(|r| r.contains("♪ An Extraordinarily"))
            .unwrap_or_else(|| panic!("{name}: the song isn't named:\n{}", col.join("\n")));
        assert!(row.contains('…'), "{name}: cut with an ellipsis: {row}");
        assert!(
            !row.contains("Keeps On Going"),
            "{name}: and cut to fit: {row}"
        );
    }
}

// ---- a custom theme borrows a preset's Pomodoro and Visualizer ------------

/// The Pomodoro/Visualizer pane's glyphs, row by row.
fn pane_glyphs(d: &Desk) -> Vec<String> {
    let r = d.app.rect_scene;
    let buf = d.term.backend().buffer();
    (r.y..r.y + r.height)
        .map(|y| (r.x..r.x + r.width).map(|x| buf[(x, y)].symbol()).collect())
        .collect()
}

/// The pane as a preset draws it in `mode`, for comparing against.
fn preset_pane(name: &str, mode: scene::Mode) -> Vec<String> {
    let mut d = Desk::open(book(&format!("mix-ref-{}", name.len()), true), 120, 35);
    d.app.theme = theme::presets()
        .into_iter()
        .find(|t| t.name == name)
        .unwrap();
    d.app.pane_mode = mode;
    d.draw();
    pane_glyphs(&d)
}

#[test]
fn a_custom_theme_mixes_one_presets_world_with_anothers_visualizer() {
    let mut d = Desk::open(book("mix", true), 120, 35);
    // F9, up from the top wraps to Custom…, Enter edits it.
    d.key(KeyCode::F(9));
    d.key(KeyCode::Up);
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::Custom { .. }));
    assert!(
        d.shows("pomodoro") && d.shows("visualizer"),
        "the pick rows are listed"
    );
    // Down past the twelve swatches to the Pomodoro row: the pane shows it.
    for _ in 0..12 {
        d.key(KeyCode::Down);
    }
    assert_eq!(d.app.pane_mode, scene::Mode::Pomodoro);
    for _ in 0..20 {
        if d.app.theme.world() == "Kanagawa" {
            break;
        }
        d.key(KeyCode::Right);
    }
    assert_eq!(d.app.theme.world(), "Kanagawa");
    assert!(d.shows("◂ Kanagawa ▸"));
    assert_eq!(
        pane_glyphs(&d),
        preset_pane("Kanagawa", scene::Mode::Pomodoro),
        "the pane previews Kanagawa's world"
    );
    // The Visualizer row: the pane switches to it, and ← goes back round.
    d.key(KeyCode::Down);
    assert_eq!(d.app.pane_mode, scene::Mode::Visualizer);
    for _ in 0..25 {
        if d.app.theme.look() == "Synthwave '84" {
            break;
        }
        d.key(KeyCode::Left);
    }
    assert_eq!(d.app.theme.look(), "Synthwave '84");
    assert_eq!(
        pane_glyphs(&d),
        preset_pane("Synthwave '84", scene::Mode::Visualizer),
        "the pane previews Synthwave's visualizer"
    );
    // Hex keys do nothing on a pick row; the colours are untouched.
    let swatches = |t: &theme::Theme| {
        (0..theme::ROLES.len())
            .map(|i| t.role(i))
            .collect::<Vec<_>>()
    };
    let before = swatches(&d.app.theme);
    d.typed("abcdef");
    assert_eq!(swatches(&d.app.theme), before);
    assert_eq!(d.app.theme.name, "Custom");
}

// ---- a book in a synced folder -----------------------------------------------

#[test]
fn a_synced_book_with_history_inside_offers_to_move_it_out() {
    const TEST_DIR: &str = "GRIMOIRE_UI_SYNCED_TEST_DIR";
    // paths::set_data_dir is process-wide. Run this test in its own child
    // process with its own temporary data folder so parallel tests cannot see
    // a redirected or deleted data directory.
    let Some(base) = std::env::var_os(TEST_DIR) else {
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("skipping: no git");
            return;
        }
        let base = tempfile::tempdir().unwrap();
        let (_, module) = module_path!().split_once("::").unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &format!("{module}::a_synced_book_with_history_inside_offers_to_move_it_out"),
                "--nocapture",
            ])
            .env(TEST_DIR, base.path())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&result.stderr)
        );
        return;
    };
    let base = PathBuf::from(base);
    grimoire_core::paths::set_data_dir(base.join("data"));
    let root = base.join("Dropbox/Salt");
    fs::create_dir_all(&root).unwrap();
    project::scaffold(&root).unwrap();
    fs::create_dir_all(root.join(".grimoire")).unwrap();
    fs::write(root.join(".grimoire/progress.toml"), "").unwrap();
    let ok = std::process::Command::new("git")
        .args(["init", "-q", "."])
        .current_dir(&root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok && root.join(".git").is_dir());

    let mut d = Desk::open(root.clone(), 120, 40);
    assert_eq!(d.app.cloud, Some(grimoire_core::cloud::Client::Dropbox));
    assert!(d.app.history_in_book);
    // A real launch says so, once per book.
    d.app.msg.clear();
    d.app.note_where_it_syncs(true);
    assert!(
        d.app
            .msg
            .contains("writing history is inside this Dropbox folder"),
        "{}",
        d.app.msg
    );
    d.app.msg.clear();
    d.app.note_where_it_syncs(true);
    assert_eq!(
        d.app.msg, "in Dropbox · conflicts are caught and kept",
        "only once"
    );
    d.draw();
    d.menu(&["File"]);
    assert!(d.shows("Move writing history out…"), "offered in the menu");
    d.choose("Move writing history out");
    assert!(!root.join(".git").exists(), "moved out: {}", d.status());
    assert!(!d.app.history_in_book);
    assert!(d.status().contains("moved out"), "{}", d.status());
    d.menu(&["File"]);
    assert!(!d.shows("Move writing history out…"), "no longer offered");
    drop(d);
}

// ---- conflict copies: shown, named, settled, undone ----------------------

const DROPBOX_COPY: &str = "01-Scene-One (Ada's conflicted copy 2026-09-25).md";

/// A book whose first scene has a Dropbox conflict copy beside it.
fn conflicted(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
    let root = book(tag, true);
    let scene = first_scene(&root);
    fs::write(
        &scene,
        "---\ntitle: \"Scene One\"\n---\n\nThe ferry left at dawn.\n",
    )
    .unwrap();
    let copy = scene.with_file_name(DROPBOX_COPY);
    fs::write(
        &copy,
        "---\ntitle: \"Scene One\"\n---\n\nThe ferry left at noon, from the laptop.\n",
    )
    .unwrap();
    (root, scene, copy)
}

fn in_trash(root: &Path, needle: &str) -> bool {
    fs::read_dir(root.join(".grimoire/trash"))
        .map(|rd| {
            rd.flatten()
                .any(|e| fs::read_to_string(e.path()).is_ok_and(|t| t.contains(needle)))
        })
        .unwrap_or(false)
}

#[test]
fn a_sync_apps_copy_is_named_in_the_tree_and_the_status_bar_warns() {
    let (root, _, _) = conflicted("conflict-badge");
    let d = Desk::open(root, 140, 42);
    assert!(d.shows("Dropbox copy"), "the tree names whose copy it is");
    assert!(
        d.rows()[0].contains("⚠ 1"),
        "the bar warns: {}",
        d.rows()[0]
    );
    // and it isn't counted: the book is only the scene's five words
    assert_eq!(d.app.project.total_words(), 5);
}

#[test]
fn a_rename_says_which_copy_couldnt_come_along() {
    let (root, scene, copy) = conflicted("conflict-stays");
    // Something else has the name the copy would get.
    let theirs = scene.with_file_name(DROPBOX_COPY.replace("Scene-One", "The-Ferry"));
    fs::write(&theirs, "Not a copy of anything.\n").unwrap();
    let mut d = Desk::open(root, 140, 42);
    let node = (d.app.project.nodes.iter()).position(|n| n.path == scene);
    let row = (d.app.visible.iter()).position(|&v| Some(v) == node);
    d.app.sel = row.unwrap();
    d.key(KeyCode::Char('r'));
    d.typed("The Ferry");
    d.key(KeyCode::Enter);
    assert!(scene.with_file_name("01-The-Ferry.md").is_file());
    assert_eq!(
        fs::read_to_string(&theirs).unwrap(),
        "Not a copy of anything.\n"
    );
    assert!(copy.is_file(), "it stays under its old name");
    assert!(d.app.msg.contains(DROPBOX_COPY), "{}", d.app.msg);
}

#[test]
fn settling_takes_the_copy_and_ctrl_z_puts_both_back() {
    let (root, scene, copy) = conflicted("conflict-take");
    let mut d = Desk::open(root.clone(), 140, 42);
    d.app.open_conflicts();
    d.draw();
    assert!(d.shows("SETTLE CONFLICTS"));
    assert!(d.shows("Scene One · Dropbox copy"));
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::Settle { .. }));
    assert!(d.shows("Take the Dropbox copy"));
    assert!(
        d.app.beside.as_ref().is_some_and(|b| b.path == copy),
        "the copy is beside the scene"
    );
    assert!(d.shows("at noon"), "and readable there");
    d.key(KeyCode::Enter); // take it
    assert!(
        fs::read_to_string(&scene)
            .unwrap()
            .contains("from the laptop")
    );
    assert!(!copy.exists() && in_trash(&root, "from the laptop"));
    assert!(!d.status().contains("conflict"), "{}", d.status());
    // Ctrl-Z, straight away from the editor: both versions as they were.
    d.ctrl('z');
    assert!(fs::read_to_string(&scene).unwrap().contains("left at dawn"));
    assert!(copy.exists(), "the copy is back beside it");
    assert!(d.rows()[0].contains("⚠ 1"), "{}", d.rows()[0]);
}

#[test]
fn keeping_the_scene_sends_the_copy_to_the_trash_and_back() {
    let (root, scene, copy) = conflicted("conflict-keep");
    let mut d = Desk::open(root.clone(), 140, 42);
    d.app.open_conflicts();
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('2'));
    assert!(fs::read_to_string(&scene).unwrap().contains("left at dawn"));
    assert!(!copy.exists() && in_trash(&root, "from the laptop"));
    d.ctrl('z');
    assert!(copy.exists());
}

#[test]
fn keeping_both_makes_a_scene_after_it_that_counts() {
    let (root, scene, copy) = conflicted("conflict-both");
    let mut d = Desk::open(root.clone(), 140, 42);
    d.app.open_conflicts();
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('3'));
    let kept = scene.with_file_name("02-Scene-One-Dropbox-copy.md");
    assert!(kept.exists(), "right after the original");
    assert!(!copy.exists());
    let title = d
        .app
        .project
        .nodes
        .iter()
        .find(|n| n.path == kept)
        .map(|n| n.title.clone());
    assert_eq!(title.as_deref(), Some("Scene One — Dropbox copy"));
    assert_eq!(d.app.project.total_words(), 5 + 8, "and both count now");
    d.ctrl('z');
    assert!(copy.exists() && !kept.exists());
}

#[test]
fn deleting_a_scene_takes_its_copies_to_the_trash_and_undo_brings_all_back() {
    let (root, scene, copy) = conflicted("conflict-delete");
    let mut d = Desk::open(root.clone(), 140, 42);
    // The tree is on the scene; ask to delete it.
    let i = d
        .app
        .project
        .nodes
        .iter()
        .position(|n| n.path == scene)
        .unwrap();
    d.app.reveal(i);
    d.app.focus = Focus::Tree;
    d.key(KeyCode::Char('d'));
    assert!(
        d.shows("and its Dropbox copy"),
        "the prompt says the copy goes too"
    );
    d.key(KeyCode::Char('y'));
    assert!(!scene.exists() && !copy.exists());
    assert!(in_trash(&root, "left at dawn") && in_trash(&root, "from the laptop"));
    d.ctrl('z');
    assert!(scene.exists() && copy.exists(), "one undo brings both back");
}

#[test]
fn r5_retrying_the_last_merge_choice_after_a_save_failure() {
    if !shelf_home("r5_retrying_the_last_merge_choice_after_a_save_failure") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = scaffold_book(dir.path().join("Ferry"), true);
    let scene = first_scene(&root);
    let base = "At dawn.\n\nThe rain passed.\n\nThe bell rang.\n";
    let mine = "At dusk.\n\nThe rain passed.\n\nThe bell cracked.\n";
    let theirs = "At noon.\n\nThe rain passed.\n\nThe bell chimed.\n";
    fs::write(&scene, mine).unwrap();
    let copy = scene.with_file_name("01-Scene-One (from drive, 2026-09-17 15-04).md");
    fs::write(&copy, theirs).unwrap();
    let base_file = dir.path().join("Shared.txt");
    fs::write(&base_file, base).unwrap();
    let mut d = Desk::open(root.clone(), 140, 42);
    d.app
        .deck
        .shell
        .backup
        .sync
        .pending
        .push(crate::sync_service::Pending {
            path: scene
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            parked: copy
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            merge_base: Some(base_file.to_string_lossy().into_owned()),
        });
    d.app.open_conflicts();
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('4'));
    assert!(matches!(d.app.overlay, Overlay::Merge { .. }));
    d.key(KeyCode::Char('1'));
    assert!(matches!(d.app.overlay, Overlay::Merge { .. }));

    let away = dir.path().join("Unplugged");
    fs::rename(&root, &away).unwrap();
    d.key(KeyCode::Char('1'));
    assert!(d.app.msg.contains("isn't there"), "{}", d.app.msg);
    fs::rename(&away, &root).unwrap();
    assert_eq!(fs::read_to_string(&scene).unwrap(), mine);
    assert_eq!(fs::read_to_string(&copy).unwrap(), theirs);

    // Nor are they lost when only the scene itself can't be written.
    #[cfg(unix)]
    {
        let chapter = scene.parent().unwrap();
        set_mode(chapter, 0o555);
        d.key(KeyCode::Char('1'));
        set_mode(chapter, 0o755);
        assert!(
            d.app.msg.contains("left both as they were"),
            "{}",
            d.app.msg
        );
        assert!(matches!(d.app.overlay, Overlay::Merge { .. }));
    }

    d.key(KeyCode::Char('2'));
    assert!(!copy.exists(), "{}", d.screen());
    let merged = fs::read_to_string(&scene).unwrap();
    assert!(
        merged.contains("At dusk.") && merged.contains("The bell chimed."),
        "{merged}"
    );
    d.ctrl('z');
    assert_eq!(fs::read_to_string(&scene).unwrap(), mine);
    assert_eq!(fs::read_to_string(&copy).unwrap(), theirs);
}

#[test]
fn merge_preserves_both_inputs_through_undo() {
    let root = book("merge-undo", true);
    let scene = first_scene(&root);
    let base = "---\ntitle: \"Scene One\"\n---\n\nThe ferry left at dawn.\n";
    let mine = "---\ntitle: \"Scene One\"\n---\n\nThe ferry left at dusk, under rain.\n";
    let theirs = "---\ntitle: \"Scene One\"\n---\n\nThe ferry left at noon, from Drive.\n";
    fs::write(&scene, mine).unwrap();
    let copy = scene.with_file_name("01-Scene-One (from drive, 2026-09-17 15-04).md");
    fs::write(&copy, theirs).unwrap();
    let base_path = root.join(".grimoire/merge-base.md");
    fs::create_dir_all(base_path.parent().unwrap()).unwrap();
    fs::write(&base_path, base).unwrap();

    let pending = || crate::sync_service::Pending {
        path: scene
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        parked: copy
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        merge_base: Some(base_path.to_string_lossy().into_owned()),
    };

    let mut d = Desk::open(root.clone(), 140, 42);
    d.app.deck.shell.backup.sync.pending.push(pending());
    d.app.open_conflicts();
    d.key(KeyCode::Enter);
    assert!(d.app.beside.as_ref().is_some_and(|b| b.path == copy));
    d.key(KeyCode::Char('4'));
    assert!(matches!(d.app.overlay, Overlay::Merge { .. }));
    d.key(KeyCode::Char('1')); // choose Yours

    assert_eq!(fs::read_to_string(&scene).unwrap(), mine);
    assert!(!copy.exists(), "unchanged Drive copy moved to Trash");
    assert!(
        in_trash(&root, "from Drive"),
        "Trash holds the unchanged Drive copy"
    );
    assert!(d.app.beside.is_none(), "secondary pane closes after merge");
    assert!(d.app.deck.shell.backup.sync.pending.is_empty());

    d.ctrl('z');
    assert_eq!(fs::read_to_string(&scene).unwrap(), mine);
    assert!(copy.exists(), "undo brings the Drive copy back");
    assert_eq!(
        fs::read_to_string(&copy).unwrap(),
        theirs,
        "undo must restore the exact original Drive paragraph"
    );

    // Stale copy changed on disk while the merge overlay is open.
    d.app.deck.shell.backup.sync.pending.push(pending());
    d.app.open_conflicts();
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('4'));
    assert!(matches!(d.app.overlay, Overlay::Merge { .. }));
    let changed_theirs =
        "---\ntitle: \"Scene One\"\n---\n\nThe ferry left at midnight, revised on Drive.\n";
    fs::write(&copy, changed_theirs).unwrap();
    d.key(KeyCode::Char('1'));
    assert_eq!(fs::read_to_string(&scene).unwrap(), mine);
    assert_eq!(fs::read_to_string(&copy).unwrap(), changed_theirs);
    assert!(
        !d.app.deck.shell.backup.sync.pending.is_empty(),
        "failed merge must keep pending state"
    );
    assert!(
        d.app.msg.contains("left both as they were"),
        "unexpected message: {}",
        d.app.msg
    );

    // Automatic merge: failed Trash move rolls back scene, retains pending, and retries cleanly.
    let auto_root = book("merge-auto-fail", true);
    let auto_scene = first_scene(&auto_root);
    let auto_base = "First.\n\nSecond.\n";
    let auto_mine = "First local.\n\nSecond.\n";
    let auto_theirs = "First.\n\nSecond drive.\n";
    let auto_merged = "First local.\n\nSecond drive.\n";
    fs::write(&auto_scene, auto_mine).unwrap();
    let auto_copy = auto_scene.with_file_name("01-Scene-One (from drive, 2026-09-17 15-04).md");
    fs::write(&auto_copy, auto_theirs).unwrap();
    let auto_base_path = auto_root.join(".grimoire/merge-base.md");
    fs::create_dir_all(auto_base_path.parent().unwrap()).unwrap();
    fs::write(&auto_base_path, auto_base).unwrap();

    let trash_path = auto_root.join(".grimoire/trash");
    let _ = fs::remove_dir_all(&trash_path);
    fs::write(&trash_path, "blocker").unwrap();

    let mut auto_d = Desk::open(auto_root.clone(), 140, 42);
    auto_d
        .app
        .deck
        .shell
        .backup
        .sync
        .pending
        .push(crate::sync_service::Pending {
            path: auto_scene
                .strip_prefix(&auto_root)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            parked: auto_copy
                .strip_prefix(&auto_root)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            merge_base: Some(auto_base_path.to_string_lossy().into_owned()),
        });
    auto_d
        .app
        .finish_merge(auto_copy.clone(), auto_merged.into(), true);
    if fs::read_to_string(&auto_scene).unwrap() != auto_mine {
        // Without atomic exchange the merge stays in the scene, the Drive copy
        // stays where it was, and Undo puts the scene back.
        assert_eq!(fs::read_to_string(&auto_scene).unwrap(), auto_merged);
        assert_eq!(fs::read_to_string(&auto_copy).unwrap(), auto_theirs);
        auto_d.ctrl('z');
        assert_eq!(fs::read_to_string(&auto_scene).unwrap(), auto_mine);
        return;
    }
    assert_eq!(
        fs::read_to_string(&auto_scene).unwrap(),
        auto_mine,
        "failed Trash move must roll back the scene"
    );
    assert_eq!(
        fs::read_to_string(&auto_copy).unwrap(),
        auto_theirs,
        "failed Trash move must leave the Drive copy intact"
    );
    assert!(
        !auto_d.app.deck.shell.backup.sync.pending.is_empty(),
        "failed automatic merge must keep pending for retry"
    );
    assert!(
        auto_d.app.msg.contains("kept the merged text at"),
        "unexpected message: {}",
        auto_d.app.msg
    );
    // The exchanged-out merge is kept under a conflict-copy name, never deleted.
    let kept_merge = fs::read_dir(auto_scene.parent().unwrap())
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| {
            path != &auto_scene && fs::read_to_string(path).ok().as_deref() == Some(auto_merged)
        });
    let kept_merge = kept_merge.expect("the merged text is kept beside the scene");
    fs::remove_file(&kept_merge).unwrap();

    fs::remove_file(&trash_path).unwrap();
    // The same versions aren't merged automatically again; settling the copy
    // by hand still works.
    auto_d
        .app
        .finish_merge(auto_copy.clone(), auto_merged.into(), true);
    assert_eq!(fs::read_to_string(&auto_scene).unwrap(), auto_mine);
    auto_d
        .app
        .finish_merge(auto_copy.clone(), auto_merged.into(), false);
    assert_eq!(fs::read_to_string(&auto_scene).unwrap(), auto_merged);
    assert!(!auto_copy.exists() && in_trash(&auto_root, "Second drive."));
    assert!(auto_d.app.deck.shell.backup.sync.pending.is_empty());
    auto_d.ctrl('z');
    assert_eq!(fs::read_to_string(&auto_scene).unwrap(), auto_mine);
    assert_eq!(fs::read_to_string(&auto_copy).unwrap(), auto_theirs);

    // Merge practice still works without touching project files.
    auto_d.app.open_merge_practice();
    assert!(matches!(
        auto_d.app.overlay,
        Overlay::Merge { copy: None, .. }
    ));
    auto_d.key(KeyCode::Char('1'));
    assert!(auto_d.app.msg.contains("Practice result:"));
}

#[test]
fn cr264_4986407927_redo_of_keep_both_survives_a_renumbered_link() {
    let root = book("keep-both-redo-link", true);
    let scene = first_scene(&root);
    let dir = scene.parent().unwrap().to_path_buf();
    let next = dir.join("02-Next.md");
    fs::write(&next, "Next.\n").unwrap();
    let copy = scene.with_file_name("01-Scene-One (from drive, 2026-09-17 15-04).md");
    fs::write(
        &copy,
        "---\ntitle: \"Scene One\"\n---\n\nDrive version. See [[02-Next]].\n",
    )
    .unwrap();
    let mut d = Desk::open(root.clone(), 140, 42);
    d.app
        .settle_as_it_is(copy.clone(), grimoire_core::project::Settle::KeepBoth);
    let moved = dir.join("03-Next.md");
    assert!(moved.is_file() && !copy.exists(), "{}", d.app.msg);
    d.ctrl('z');
    assert!(next.is_file() && copy.is_file(), "{}", d.app.msg);
    d.ctrl('y');
    assert!(
        moved.is_file() && !copy.exists(),
        "redo settles it again: {}",
        d.app.msg
    );
}

#[test]
fn cr264_4986194906_a_reload_keeps_the_title_of_unsaved_front_matter() {
    let root = book("reload-kept-front", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root.clone(), 140, 42);
    let at = |d: &Desk| {
        d.app
            .project
            .nodes
            .iter()
            .position(|n| n.path == scene)
            .unwrap()
    };
    let i = at(&d);
    let n = &mut d.app.project.nodes[i];
    n.front = Some("title: \"Kept Title\"\n".into());
    n.dirty = true;
    let _ = d.app.reload_tree();
    let i = at(&d);
    assert_eq!(d.app.project.nodes[i].title, "Kept Title");
}

#[test]
fn cr264_4985956292_a_rolled_back_automatic_merge_is_not_retried_every_tick() {
    let root = book("merge-auto-held", true);
    let scene = first_scene(&root);
    let base = "First.\n\nSecond.\n";
    let mine = "First local.\n\nSecond.\n";
    let theirs = "First.\n\nSecond drive.\n";
    let merged = "First local.\n\nSecond drive.\n";
    fs::write(&scene, mine).unwrap();
    let copy = scene.with_file_name("01-Scene-One (from drive, 2026-09-17 15-04).md");
    fs::write(&copy, theirs).unwrap();
    let base_path = root.join(".grimoire/merge-base.md");
    fs::create_dir_all(base_path.parent().unwrap()).unwrap();
    fs::write(&base_path, base).unwrap();
    let trash_path = root.join(".grimoire/trash");
    let _ = fs::remove_dir_all(&trash_path);
    fs::write(&trash_path, "blocker").unwrap();
    let mut d = Desk::open(root.clone(), 140, 42);
    d.app
        .deck
        .shell
        .backup
        .sync
        .pending
        .push(crate::sync_service::Pending {
            path: scene
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            parked: copy
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            merge_base: Some(base_path.to_string_lossy().into_owned()),
        });
    let kept = |dir: &Path| {
        fs::read_dir(dir)
            .unwrap()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| {
                path != &scene && fs::read_to_string(path).ok().as_deref() == Some(merged)
            })
            .count()
    };
    let dir = scene.parent().unwrap().to_path_buf();
    d.app.tick_sync();
    if fs::read_to_string(&scene).unwrap() != mine {
        return; // no atomic exchange here: the merge stays in the scene
    }
    assert_eq!(kept(&dir), 1, "{}", d.app.msg);
    for _ in 0..3 {
        d.app.tick_sync();
    }
    assert_eq!(
        kept(&dir),
        1,
        "the same merge isn't tried again on every tick"
    );
    assert_eq!(fs::read_to_string(&scene).unwrap(), mine);
    // Writing the scene again, even with the same words, ends the hold, and
    // with Trash back the merge goes through.
    // That holds even when the modified time is put back afterwards, as a
    // sync client might.
    fs::remove_file(&trash_path).unwrap();
    let modified = fs::metadata(&scene).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&scene, "First changed.\n\nSecond.\n").unwrap();
    fs::write(&scene, mine).unwrap();
    fs::File::options()
        .write(true)
        .open(&scene)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(fs::metadata(&scene).unwrap().modified().unwrap(), modified);
    d.app.tick_sync();
    assert_eq!(fs::read_to_string(&scene).unwrap(), merged, "{}", d.app.msg);
    assert!(!copy.exists());
}

// ---- files a sync client hasn't delivered -----------------------------------

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// An online-only scene with no connection: the book opens, the row says it
/// can't be read, and typing into it is refused with the reason — nothing is
/// ever written over it.
#[cfg(unix)]
#[test]
fn a_scene_that_cannot_be_read_opens_as_a_row_that_says_so() {
    let root = book("unreadable", true);
    let scene = first_scene(&root);
    let before = fs::read(&scene).unwrap();
    set_mode(&scene, 0o000);
    let mut d = Desk::open(root.clone(), 120, 35);
    assert!(
        d.status().contains("can't be read right now"),
        "{}",
        d.status()
    );
    assert!(d.shows("can't read"), "the row carries the reason");
    d.key(KeyCode::Tab);
    d.typed("x");
    assert!(d.status().contains("can't be edited yet"), "{}", d.status());
    assert_eq!(d.app.project.dirty_count(), 0);
    set_mode(&scene, 0o644);
    assert_eq!(fs::read(&scene).unwrap(), before, "never written");
}

/// A scene that becomes unreadable while it has unsaved words: the save
/// waits (it doesn't fail, and it doesn't write), the words are kept in
/// recovery, and the status bar says it's waiting.
#[cfg(unix)]
#[test]
fn unsaved_words_wait_for_a_file_that_cannot_be_read() {
    let root = book("waiting", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root.clone(), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("Kept.");
    set_mode(&scene, 0o000);
    assert!(d.app.commit_saves(), "waiting isn't a failure");
    d.draw();
    assert!(d.rows()[0].contains("◌ 1"), "{}", d.rows()[0]);
    assert!(d.app.msg.contains("can't be saved yet"), "{}", d.app.msg);
    assert_eq!(d.app.project.dirty_count(), 1, "still unsaved, not dropped");
    let rel = scene.strip_prefix(&root).unwrap();
    let kept = root.join(".grimoire/recovery").join(rel);
    assert!(
        fs::read_to_string(&kept).unwrap().contains("Kept."),
        "a copy in recovery"
    );
    set_mode(&scene, 0o644);
    assert!(
        !fs::read_to_string(&scene).unwrap().contains("Kept."),
        "not written while it couldn't be checked"
    );
    // Readable again: the next save goes through.
    d.app.project.nodes[d.app.open.unwrap()].disk.unavailable = None;
    assert!(d.app.commit_saves());
    assert!(fs::read_to_string(&scene).unwrap().contains("Kept."));
}

// ---- export: TKs first, the manuscript's look, the author's details ---------

/// A seen project with words in its first scene, the export box open.
fn export_desk(tag: &str, words: &str) -> Desk {
    let root = book(tag, true);
    let scene = first_scene(&root);
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, format!("{text}\n{words}\n")).unwrap();
    let mut d = Desk::open(root, 120, 40);
    d.app.open_export();
    d.draw();
    d
}

/// The rows under the formats and the acts, each by its number.
struct Rows {
    how_much: usize,
    look: usize,
    paperback: usize,
    ebook: usize,
    author: usize,
    paper: usize,
    button: usize,
}

fn export_rows(d: &Desk) -> Rows {
    let Overlay::Export { parts, .. } = &d.app.overlay else {
        panic!("the export box isn't up");
    };
    // Word, PDF, paperback, ebook, Markdown; then each act.
    let how_much = 5 + parts.len();
    Rows {
        how_much,
        look: how_much + 1,
        paperback: how_much + 2,
        ebook: how_much + 3,
        author: how_much + 4,
        paper: how_much + 5,
        button: how_much + 6,
    }
}

fn go_to(d: &mut Desk, row: usize) {
    for _ in 0..20 {
        if picked(d) == Some(row) {
            return;
        }
        d.key(KeyCode::Down);
    }
    panic!("row {row} not reached");
}

/// The row the export box is on; `None` when it isn't up.
fn picked(d: &Desk) -> Option<usize> {
    match d.app.overlay {
        Overlay::Export { sel, .. } => Some(sel),
        _ => None,
    }
}

fn toml(d: &Desk) -> String {
    fs::read_to_string(d.root.join("project.toml")).unwrap()
}

/// Rub out what's in the row that's picked, and paste `words` there.
fn fill(d: &mut Desk, words: &str) {
    d.keys(&[KeyCode::Backspace; 80]);
    d.app.paste_overlay(words);
    d.draw();
}

#[test]
fn essay_export_waits_until_the_current_manuscript_can_be_saved() {
    let mut d = Desk::open(book("essay-export-waits-for-save", true), 120, 40);
    d.app.project.meta.export_profile = "mla-9".into();
    d.app.project.meta.mla = grimoire_core::project::MlaDetails {
        name: "A. Writer".into(),
        surname: "Writer".into(),
        instructor: "Professor Gray".into(),
        course: "Literature".into(),
        date: "24 November 2026".into(),
    };
    d.app.focus = Focus::Editor;
    d.typed("The new argument belongs in the paper. ");
    let scene = first_scene(&d.root);
    let original = fs::read_to_string(&scene).unwrap();
    let index = d.app.open.unwrap();
    d.app.project.nodes[index].disk.unavailable = Some(grimoire_core::project::Unavailable {
        tag: "waiting",
        why: "The file cannot be checked yet".into(),
    });
    d.app.open_export();
    d.typed("x");
    assert!(!d.root.join("exports").exists());
    assert_eq!(fs::read_to_string(&scene).unwrap(), original);
    assert!(d.app.msg.contains("Export paused"));
    assert!(d.app.project.nodes[index].body.contains("new argument"));
    d.app.project.nodes[index].disk.unavailable = None;
    d.typed("x");
    assert!(d.root.join("exports").exists(), "{}", d.rows().join("\n"));
    assert!(fs::read_to_string(&scene).unwrap().contains("new argument"));
}

#[test]
fn unified_export_preflight_validates_links_assets_footnotes_privacy_and_continuity_at_four_sizes()
{
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let root = book(&format!("unified-preflight-{width}"), true);
        let scene = first_scene(&root);
        let original = fs::read_to_string(&scene).unwrap();
        fs::write(
            &scene,
            format!(
                "{original}\nSee [[UnresolvedPlace]] and ![missing](assets/absent.png).\nUnclosed %% comment here.\n"
            ),
        )
        .unwrap();
        let mut d = Desk::open(root.clone(), width, height);
        d.app.open_export();
        d.key(KeyCode::Char('p'));
        assert!(d.shows("EXPORT PREFLIGHT"));
        assert!(d.shows("Loaded source snapshot"));
        d.key(KeyCode::End);
        assert!(d.shows("UnresolvedPlace"));
        assert!(d.shows("assets/absent.png"));
        assert!(d.shows("is never closed"));
        assert!(!root.join("exports").exists());
        d.key(KeyCode::Esc);
        assert!(d.shows("EXPORT FOR READERS"));
        d.key(KeyCode::Esc);
    }
}

#[test]
fn export_preflight_reviews_selected_source_without_writing_at_four_sizes() {
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let root = book(&format!("preflight-{width}"), true);
        let scene = first_scene(&root);
        let original = fs::read_to_string(&scene).unwrap();
        fs::write(
            &scene,
            format!("{original}\nλ claim[^lost]. TODO here.\n\n%% [^hidden]: secret %%\n"),
        )
        .unwrap();
        let before = fs::read(&scene).unwrap();
        let mut d = Desk::open(root.clone(), width, height);
        let editor = d.app.editor.text();
        d.app.open_export();
        if let Overlay::Export { formats, .. } = &mut d.app.overlay {
            formats[2] = true; // Paperback sets footnotes too; the review is unchanged by it.
        }
        d.key(KeyCode::Char('p'));
        assert!(d.shows("EXPORT PREFLIGHT"));
        assert!(d.shows("Loaded source snapshot"));
        assert!(!d.shows("Rich export is blocked"));
        d.key(KeyCode::End);
        assert!(d.shows("lost"));
        assert!(d.shows("TODO"));
        assert!(!d.shows("hidden"));
        assert!(!root.join("exports").exists());
        d.key(KeyCode::Esc);
        assert!(d.shows("EXPORT FOR READERS"));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.editor.text(), editor);
        assert_eq!(fs::read(&scene).unwrap(), before);
    }
}

#[test]
fn the_rainbow_flows_over_time() {
    let mut d = Desk::open(book("rainbow-flow", true), 120, 35);
    d.app.theme = theme::presets()
        .into_iter()
        .find(|t| t.is_rainbow())
        .unwrap();
    let corner = |d: &Desk| d.term.backend().buffer()[(0, 1)].fg;
    d.draw();
    let before = corner(&d);
    // A quarter of a cycle later the same cell is a different colour.
    std::thread::sleep(std::time::Duration::from_secs_f32(ui::RAINBOW_CYCLE / 4.0));
    d.draw();
    assert_ne!(corner(&d), before, "the border's colour moved");
    // And the phase always stays on the wheel.
    let p = ui::rainbow_phase();
    assert!((0.0..360.0).contains(&p));
}

// ---- help -------------------------------------------------------------------

/// The topic the help is open on, by id; None if it isn't open.
fn help_topic(d: &Desk) -> Option<&'static str> {
    match &d.app.overlay {
        Overlay::Help { sel, .. } => Some(crate::help::TOPICS[*sel].id),
        _ => None,
    }
}

fn reading(d: &Desk) -> bool {
    matches!(d.app.overlay, Overlay::Help { reading: true, .. })
}

#[test]
fn the_menu_has_a_help_row_that_opens_it() {
    let mut d = Desk::open(book("help-menu", true), 120, 35);
    d.menu(&["Help"]);
    assert!(d.shows("▸ Help…"), "the menu offers it");
    d.key(KeyCode::Enter);
    assert_eq!(
        help_topic(&d),
        Some("outline"),
        "the topic for the pane it was opened from"
    );
    assert!(d.shows("HELP"));
    // `?` from the menu itself, too.
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
    d.key(KeyCode::Char('?'));
    assert!(help_topic(&d).is_some());
}

#[test]
fn question_mark_in_the_outline_opens_the_help_on_the_outline() {
    let mut d = Desk::open(book("help-q", true), 120, 35);
    assert_eq!(d.app.focus, Focus::Tree);
    d.key(KeyCode::Char('?'));
    assert_eq!(help_topic(&d), Some("outline"));
    assert!(d.shows("The outline"));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None, "Esc closes it");
    assert_eq!(d.app.focus, Focus::Tree);
}

#[test]
fn question_mark_on_the_page_is_typed() {
    let mut d = Desk::open(book("help-type", true), 140, 42);
    d.key(KeyCode::Tab);
    // `?` can't be the help here, so the status bar names F1 where it fits.
    d.typed("Who?");
    assert_eq!(d.app.overlay, Overlay::None);
    assert!(scene_text(&d).contains("Who?"), "{}", scene_text(&d));
}

#[test]
fn f1_opens_the_help_from_anywhere_and_closes_it_again() {
    let mut d = Desk::open(book("help-f1", true), 120, 35);
    d.key(KeyCode::F(1));
    assert_eq!(help_topic(&d), Some("outline"));
    d.key(KeyCode::F(1));
    assert_eq!(d.app.overlay, Overlay::None, "F1 again closes it");
    d.key(KeyCode::Tab);
    d.key(KeyCode::F(1));
    assert_eq!(help_topic(&d), Some("writing"));
    assert!(!d.menu_open(), "F1 isn't the menu any more");
    d.key(KeyCode::Esc);
    // Over a dialog: the help, then the dialog again.
    d.app.open_export();
    d.draw();
    d.key(KeyCode::F(1));
    assert_eq!(help_topic(&d), Some("compile"));
    assert!(d.shows("William Shunn"));
    d.key(KeyCode::Esc);
    assert!(
        matches!(d.app.overlay, Overlay::Export { .. }),
        "closing the help goes back to the dialog"
    );
}

/// A desk with music on (nothing polled) and the keys' commands caught.
fn music_desk(tag: &str) -> (Desk, std::sync::mpsc::Receiver<music::Cmd>) {
    music_desk_at(book(tag, true))
}

fn music_desk_at(root: PathBuf) -> (Desk, std::sync::mpsc::Receiver<music::Cmd>) {
    let setup = Setup {
        music: music::Config {
            source: music::Source::YouTubeMusic,
            ..music::Config::default()
        },
        theme: theme::default_theme(),
        settings: Settings::default(),
        background: false,
    };
    let mut app = App::with(Project::load(&root).unwrap(), setup).unwrap();
    isolate_desk_storage(&mut app, &root);
    let rx = app.music.catch_commands();
    let mut d = Desk {
        app,
        term: Terminal::new(TestBackend::new(140, 42)).unwrap(),
        armed: false,
        left: false,
        root,
    };
    d.draw();
    (d, rx)
}

fn focus_on(d: &mut Desk, pane: Focus) {
    for _ in 0..6 {
        if d.app.focus == pane {
            return;
        }
        d.key(KeyCode::Tab);
    }
    panic!("Tab never reached {pane:?}");
}

#[test]
fn each_place_opens_the_help_on_its_own_topic() {
    let open = |d: &mut Desk| {
        d.key(KeyCode::F(1));
        let id = help_topic(d);
        d.key(KeyCode::F(1));
        id
    };
    let (root, _, _) = conflicted("help-where");
    let mut d = Desk::open(root, 140, 42);
    assert_eq!(open(&mut d), Some("outline"));
    d.key(KeyCode::Tab);
    assert_eq!(open(&mut d), Some("writing"));
    d.ctrl('d');
    assert_eq!(open(&mut d), Some("focus"));
    d.ctrl('d');
    focus_on(&mut d, Focus::Clearing);
    assert_eq!(open(&mut d), Some("pomodoro"));
    d.key(KeyCode::Right);
    assert_eq!(d.app.pane_mode, scene::Mode::Visualizer);
    d.key(KeyCode::Char('?'));
    assert_eq!(help_topic(&d), Some("visualizer"));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Left);

    // A scene beside, and settling conflicts.
    d.app.open_beside_picker();
    d.draw();
    d.key(KeyCode::Enter);
    assert!(d.app.beside.is_some(), "{}", d.app.msg);
    focus_on(&mut d, Focus::Beside);
    assert_eq!(open(&mut d), Some("beside"));
    d.app.open_conflicts();
    d.draw();
    assert_eq!(open(&mut d), Some("sync"));

    let mut d = with_wren("help-note");
    focus_on(&mut d, Focus::Codex);
    d.key(KeyCode::Char('?'));
    assert_eq!(help_topic(&d), Some("notebook"));

    let (mut d, _rx) = music_desk("help-music");
    focus_on(&mut d, Focus::Clearing);
    d.app.pane_mode = scene::Mode::Music;
    d.key(KeyCode::Char('?'));
    assert_eq!(help_topic(&d), Some("music"));
    d.key(KeyCode::Esc);

    // Export Commonplace chooser opens Outline notes on F1 and returns to the chooser.
    d.app
        .commonplace
        .set_paths(d.root.join("Commonplace"), d.root.join("commonplace-cache"));
    d.app
        .switch_desk_view(crate::app::outline::DeskView::Outline);
    d.menu(&["File", "Export Commonplace…"]);
    assert!(matches!(d.app.overlay, Overlay::ExportCommonplace { .. }));
    assert_eq!(open(&mut d), Some("outline-notes"));
    assert!(matches!(d.app.overlay, Overlay::ExportCommonplace { .. }));
}

#[test]
fn typing_searches_every_topic_and_enter_opens_the_first() {
    let mut d = Desk::open(book("help-search", true), 120, 35);
    d.key(KeyCode::F(1));
    assert!(d.shows("The corkboard"), "every topic listed");
    d.typed("shunn");
    assert!(d.shows("search shunn"));
    assert!(d.shows("Compile: the manuscript"));
    assert!(!d.shows("The corkboard"), "topics that don't mention it go");
    assert_eq!(help_topic(&d), Some("compile"));
    // Backspace edits the search.
    d.key(KeyCode::Backspace);
    assert!(d.shows("search shun"));
    d.typed("n");
    d.key(KeyCode::Enter);
    assert!(reading(&d));
    assert!(d.shows("William Shunn"));
    // Esc clears the search first, then closes.
    d.key(KeyCode::Esc);
    assert!(matches!(&d.app.overlay, Overlay::Help { query, .. } if query.is_empty()));
    assert!(d.shows("The corkboard"));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    // Nothing found says so, and Enter does nothing.
    d.key(KeyCode::F(1));
    d.typed("zzqqxx");
    assert!(d.shows("no topic matches"));
    d.key(KeyCode::Enter);
    assert!(!reading(&d));
}

#[test]
fn find_anything_reaches_every_topic_but_actions_come_first() {
    let mut d = Desk::open(book("help-palette", true), 120, 35);
    let empty = palette::filter(&palette::entries(&d.app), "");
    assert!(
        empty.iter().any(|e| e.action == palette::Action::Help)
            && !empty
                .iter()
                .any(|e| matches!(e.action, palette::Action::HelpTopic(_))),
        "an empty search lists Help, not every topic"
    );
    d.ctrl('k');
    d.typed("sprint");
    d.key(KeyCode::Enter);
    assert!(
        matches!(d.app.overlay, Overlay::Sprint { .. }),
        "\"sprint\" starts one: {:?}",
        d.app.overlay
    );
    d.key(KeyCode::Esc);
    d.ctrl('k');
    d.typed("help sprint");
    d.key(KeyCode::Enter);
    assert_eq!(help_topic(&d), Some("sprints"));
    assert!(reading(&d), "a topic chosen by name opens to read");
    d.key(KeyCode::Esc);
    d.ctrl('k');
    d.typed("help");
    d.key(KeyCode::Enter);
    assert_eq!(
        help_topic(&d),
        Some("outline"),
        "Help on its own: where you are"
    );
}

/// The last line of a topic's words, as the article sets it.
fn last_words(id: &str, width: usize) -> String {
    let t = theme::default_theme();
    let body = crate::help::TOPICS[crate::help::index(id)].body;
    let lines = crate::app::overlays::help_lay_out(body, width, &t);
    let last = lines.iter().rev().find(|l| l.width() > 0).unwrap();
    last.spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect::<String>()
        .trim()
        .to_string()
}

#[test]
fn the_longest_article_pages_down_to_its_last_line() {
    let longest = crate::help::TOPICS
        .iter()
        .max_by_key(|t| t.body.len())
        .unwrap();
    let mut d = Desk::open(book("help-long", true), 80, 24);
    d.app.open_help(Some(longest.id));
    d.draw();
    assert!(reading(&d));
    // The article's column at 80 wide: the box, the list, the margins.
    let width = (80 - 4 - 2) - 30 - 4;
    let end = last_words(longest.id, width);
    assert!(!d.shows(&end), "{end:?} starts below the fold");
    assert!(d.shows("↓ more"));
    for _ in 0..200 {
        if !d.shows("↓ more") {
            break;
        }
        d.key(KeyCode::PageDown);
    }
    assert!(d.shows(&end), "PgDn reaches {end:?}");
    assert!(!d.shows("↓ more"));
    d.key(KeyCode::PageDown);
    assert!(d.shows(&end), "and stops there");
    d.key(KeyCode::Home);
    assert!(!d.shows(&end));
    // The wheel reads on too, wherever the pointer is.
    d.app.on_scroll(40, 10, true);
    d.draw();
    assert!(matches!(d.app.overlay, Overlay::Help { scroll: 3, .. }));
    d.app.on_scroll(40, 10, false);
    d.draw();
    assert!(matches!(d.app.overlay, Overlay::Help { scroll: 0, .. }));
    d.key(KeyCode::End);
    assert!(d.shows(&end));
    d.key(KeyCode::PageUp);
    assert!(!d.shows(&end), "PgUp comes back");
}

#[test]
fn every_topic_fits_and_scrolls_at_80x24_and_120x35() {
    // Set at any width, no line is wider than the column it's set in.
    let t = theme::default_theme();
    for topic in crate::help::TOPICS {
        for width in 12..=120 {
            for line in crate::app::overlays::help_lay_out(topic.body, width, &t) {
                assert!(line.width() <= width, "{} at {width}: {line:?}", topic.id);
            }
        }
    }
    // And every word is there, whole: lines break between words. (Sorted,
    // since a table's key and its words are side by side.)
    for topic in crate::help::TOPICS {
        let words = |text: &str| -> Vec<String> {
            text.split_whitespace()
                .filter(|w| *w != "•")
                .map(String::from)
                .collect()
        };
        let runs = |r: &[crate::help::Run]| r.iter().map(|r| r.text.as_str()).collect::<String>();
        let mut want = Vec::new();
        for b in crate::help::parse(topic.body) {
            use crate::help::Block as B;
            match b {
                B::Heading(_, r) | B::Paragraph(r) | B::Bullet(r) => want.extend(words(&runs(&r))),
                B::Row { head: true, .. } => {}
                B::Row { key, text, .. } => {
                    want.extend(words(&runs(&key)));
                    want.extend(words(&runs(&text)));
                }
            }
        }
        let mut set: Vec<String> = crate::app::overlays::help_lay_out(topic.body, 60, &t)
            .iter()
            .flat_map(|l| {
                words(
                    &l.spans
                        .iter()
                        .map(|s| s.content.as_ref())
                        .collect::<String>(),
                )
            })
            .collect();
        set.sort();
        want.sort();
        assert_eq!(set, want, "{}", topic.id);
    }
    // Drawn, top and bottom, side by side and one at a time, nothing breaks
    // and the box's right edge is never written over.
    for (w, h) in [(80, 24), (120, 35), (60, 20)] {
        let mut d = Desk::open(book(&format!("help-fit{w}"), true), w, h);
        for topic in crate::help::TOPICS {
            d.app.open_help(Some(topic.id));
            d.draw();
            let right = d.rows()[3].chars().rev().nth(2).unwrap();
            assert_eq!(right, '│', "{} at {w}x{h}", topic.id);
            d.key(KeyCode::End);
            assert!(
                !d.shows("↓ more"),
                "{} at {w}x{h}: End is the end",
                topic.id
            );
            let last = d.rows()[h as usize - 4].clone();
            assert!(
                last.trim_end().ends_with("│ │"),
                "{} at {w}x{h}: {last}",
                topic.id
            );
            d.key(KeyCode::F(1));
        }
    }
}

#[test]
fn desk_round7_help_gives_narrow_boxes_the_keys_that_work() {
    let keys = include_str!("../assets/help/24-every-key.md");
    assert!(
        keys.contains(
            "If a box is open in a narrow view, press Ctrl-D for room or Esc to close it."
        )
    );
}

#[test]
fn cr261_review_credential_help_says_the_check_covers_only_the_part_before_the_at() {
    let help = include_str!("../assets/help/18-compile.md");
    let flat = help.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("password before the @"), "{flat}");
    assert!(
        flat.contains("That check only covers the part before the @."),
        "{flat}"
    );
    assert!(
        flat.contains("`?username=…&password=…`, is sent as typed"),
        "{flat}"
    );
}

#[test]
fn desk_review_help_uses_current_layout_path_and_topic() {
    for topic in crate::help::TOPICS {
        assert!(!topic.body.contains("desk-pairs/"), "{}", topic.name);
        assert!(
            !topic.body.contains("*Side-by-side views*"),
            "{}",
            topic.name
        );
    }
    let disk = &crate::help::TOPICS[crate::help::index("on-disk")];
    assert!(disk.body.contains("desk-layouts/"));
}

/// Rows that only read again, or step back, say all there is to say themselves.
#[test]
fn every_settings_row_is_in_the_help() {
    use crate::app::shell::{menu, page_choices};
    let words = crate::help::TOPICS
        .iter()
        .map(|t| t.body.to_lowercase().replace(['`', '*'], ""))
        .collect::<Vec<_>>()
        .join(" ");
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = |label: &str| {
        let mut n = label.to_lowercase();
        for cut in ["\n", " · ", ": ", " (", "…", " -10%", " +10%"] {
            if let Some(i) = n.find(cut) {
                n.truncate(i);
            }
        }
        let n = n.trim_start_matches([' ', '↳']).trim_end();
        let n = n.strip_prefix("turn ").unwrap_or(n);
        let on_off = n.strip_suffix(" off").or(n.strip_suffix(" on"));
        on_off.unwrap_or(n).to_string()
    };
    let mut d = Desk::open(book("settings-in-help", true), 120, 35);
    let mut missing = std::collections::BTreeSet::new();
    for linked in [false, true] {
        d.app.deck.shell.backup.status.google_connected = linked;
        for (group, pages) in menu() {
            for page in std::iter::once(group).chain(*pages) {
                for label in page_choices(&d.app, *page) {
                    let n = name(&label);
                    let small = ["refresh", "retry", "cancel", "read saved", "check display"];
                    if !small.iter().any(|s| n.starts_with(s)) && !words.contains(&n) {
                        missing.insert(label);
                    }
                }
            }
        }
    }
    assert!(missing.is_empty(), "not in the help: {missing:#?}");
}

#[test]
fn every_palette_action_is_explained_in_the_help() {
    let words: String = crate::help::TOPICS
        .iter()
        .map(|t| format!("{}\n{}", t.name, t.body))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase()
        .replace(['`', '*'], "");
    // An entry's name without what it says about itself: "Delete (to the
    // trash)" is "delete", "Turn spellcheck off" is "spellcheck".
    let name = |label: &str| {
        let mut n = label.to_lowercase();
        for cut in [" (", " — ", ": "] {
            if let Some(i) = n.find(cut) {
                n.truncate(i);
            }
        }
        let n = n.trim_end_matches('…');
        let n = n.strip_prefix("turn ").unwrap_or(n);
        let n = n
            .strip_suffix(" off")
            .or(n.strip_suffix(" on"))
            .unwrap_or(n);
        n.to_string()
    };
    // Every row, with everything that changes a row's name both ways.
    let (root, _, _) = conflicted("help-coverage");
    let mut d = Desk::open(root, 120, 35);
    let mut missing = Vec::new();
    for on in [false, true] {
        d.app.focus_mode = on;
        d.app.echo_on = on;
        d.app.spell_on = on;
        d.app.icons_on = on;
        d.app.typewriter = on;
        d.app.formatting = on;
        d.app.outline_beside = on;
        d.app.history_in_book = on;
        for e in palette::entries(&d.app) {
            use palette::Action as A;
            if matches!(
                e.action,
                A::Open(_) | A::Theme(_) | A::Beside(_) | A::HelpTopic(_)
            ) {
                continue;
            }
            if !words.contains(&name(&e.label)) {
                missing.push(e.label);
            }
        }
    }
    assert!(missing.is_empty(), "the help never names: {missing:?}");
}

/// A key as "Every key" writes it — `Ctrl-K`, `Alt-↑`, `Shift-Tab`, `PgDn`,
/// `Space`, `F7`, `?` — as the terminal sends it.
fn key_named(name: &str) -> KeyEvent {
    let mut mods = KeyModifiers::NONE;
    let mut rest = name;
    loop {
        if let Some(r) = rest.strip_prefix("Ctrl-") {
            mods |= KeyModifiers::CONTROL;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Alt-") {
            mods |= KeyModifiers::ALT;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Shift-") {
            mods |= KeyModifiers::SHIFT;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Super+") {
            mods |= KeyModifiers::SUPER;
            rest = r;
        } else {
            break;
        }
    }
    let code = match rest {
        "Super" => KeyCode::Modifier(ModifierKeyCode::LeftSuper),
        "Esc" => KeyCode::Esc,
        "Enter" => KeyCode::Enter,
        "Tab" if mods.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
        "Tab" => KeyCode::Tab,
        "Space" => KeyCode::Char(' '),
        "Home" => KeyCode::Home,
        "End" => KeyCode::End,
        "PgUp" => KeyCode::PageUp,
        "PgDn" => KeyCode::PageDown,
        "Backspace" => KeyCode::Backspace,
        "Delete" => KeyCode::Delete,
        "↑" => KeyCode::Up,
        "↓" => KeyCode::Down,
        "←" => KeyCode::Left,
        "→" => KeyCode::Right,
        f if f.len() > 1 && f.starts_with('F') => KeyCode::F(f[1..].parse().unwrap()),
        c if c.chars().count() == 1 => {
            let c = c.chars().next().unwrap();
            // Ctrl-K is sent as a small k.
            KeyCode::Char(if mods.is_empty() {
                c
            } else {
                c.to_ascii_lowercase()
            })
        }
        other => panic!("\"Every key\" has a key this test can't press: {other:?}"),
    };
    KeyEvent::new(code, mods)
}

/// Everything a key could have changed that a writer would notice.
fn noticed(d: &Desk) -> String {
    let e = &d.app.editor;
    format!(
        "{:?}|{:?}|{:?}|{}|{},{},{}|{}|{}|{:?}|{:?}|{:?}|{:?}",
        d.rows(),
        d.app.overlay,
        d.app.focus,
        d.app.msg,
        e.cy,
        e.cx,
        e.scroll,
        d.left,
        d.app.sel,
        d.app.pane_mode,
        d.app
            .project
            .nodes
            .iter()
            .map(|n| &n.path)
            .collect::<Vec<_>>(),
        d.app.codex,
        d.app.beside,
    )
}

/// Every key "Every key" lists, by its section: what to press first so that
/// pressing it has something to do. Kept by hand, and checked against the
/// help both ways, so neither can change without the other.
const EVERY_KEY: &[(&str, &str, &[&str])] = &[
    ("Everywhere", "Esc", &[]),
    ("Everywhere", "F1", &[]),
    ("Everywhere", "?", &[]),
    ("Everywhere", "Ctrl-K", &[]),
    ("Everywhere", "Super", &[]),
    ("Everywhere", "Super+1", &["Super+3"]),
    ("Everywhere", "Super+2", &[]),
    ("Everywhere", "Super+3", &[]),
    ("Everywhere", "Super+4", &[]),
    ("Everywhere", "Tab", &[]),
    ("Everywhere", "Shift-Tab", &[]),
    ("Everywhere", "Ctrl-S", &[]),
    ("Everywhere", "Ctrl-Q", &[]),
    ("Everywhere", "Ctrl-Z", &["n", "Enter"]),
    ("Everywhere", "Ctrl-Y", &["n", "Enter", "Ctrl-Z"]),
    ("Everywhere", "Ctrl-F", &["Tab"]),
    ("Everywhere", "Ctrl-D", &[]),
    ("Everywhere", "Ctrl-P", &[]),
    ("Everywhere", "Ctrl-Alt-P", &["Tab"]),
    ("Everywhere", "Ctrl-T", &[]),
    ("Everywhere", "Ctrl-O", &["Tab"]),
    ("Everywhere", "Ctrl-V", &["Tab"]),
    ("Everywhere", "Ctrl-A", &["Tab"]),
    ("Everywhere", "Ctrl-B", &["Tab"]),
    ("Everywhere", "Ctrl-I", &["Tab"]),
    ("Everywhere", "Alt-↑", &["n", "Enter"]),
    ("Everywhere", "Alt-↓", &[]),
    ("Everywhere", "F2", &[]),
    ("Everywhere", "F3", &["F2"]),
    ("Everywhere", "F4", &[]),
    ("Everywhere", "F5", &[]),
    ("Everywhere", "F6", &[]),
    ("Everywhere", "F7", &[]),
    ("Everywhere", "F8", &[]),
    ("Everywhere", "F9", &[]),
    ("Everywhere", "F10", &[]),
    ("Everywhere", "F11", &[]),
    ("Outline", "n", &[]),
    ("Outline", "Enter", &[]),
    ("Outline", "Ctrl-S", &["n", "c"]),
    ("Outline", "Esc", &["n"]),
    ("Outline", "↑", &[]),
    ("Outline", "↓", &["↑"]),
    ("Outline", "→", &[]),
    ("Outline", "←", &["→"]),
    ("Outline", "p", &[]),
    ("Outline", "t", &["p"]),
    ("Outline", "Shift-C", &[]),
    ("Outline", "i", &[]),
    ("Outline", "Delete", &[]),
    ("Outline", "Shift-Delete", &[]),
    ("Outline", "Ctrl-Z", &["Delete"]),
    ("Outline", "c", &[]),
    ("Study", "Enter", &[]),
    ("Study", "Space", &[]),
    ("Study", "0", &["Enter"]),
    ("Study", "1", &["Enter"]),
    ("Study", "2", &["Enter"]),
    ("Study", "3", &["Enter"]),
    ("Study", "4", &["Enter"]),
    ("Study", "5", &["Enter"]),
    ("Study", "f", &[]),
    ("Study", "↑", &["Enter", "↓"]),
    ("Study", "↓", &["Enter"]),
    ("Study", "r", &[]),
    ("Study", "Esc", &["f"]),
    ("The outline", "↑", &[]),
    ("The outline", "↓", &["↑"]),
    ("The outline", "j", &["↑"]),
    ("The outline", "k", &[]),
    ("The outline", "→", &["↑", "←"]),
    ("The outline", "l", &["↑", "←"]),
    ("The outline", "←", &["↑"]),
    ("The outline", "h", &["↑"]),
    ("The outline", "Enter", &["↑"]),
    ("The outline", "Space", &["↑"]),
    ("The outline", "n", &[]),
    ("The outline", "c", &[]),
    ("The outline", "p", &[]),
    ("The outline", "N", &[]),
    ("The outline", "r", &[]),
    ("The outline", "d", &[]),
    ("The outline", "u", &[]),
    ("The outline", "i", &[]),
    ("The outline", "K", &["n", "Enter"]),
    ("The outline", "J", &[]),
    ("The outline", "H", &[]),
    ("The outline", "b", &[]),
    ("The outline", "v", &["↓"]),
    ("The outline", "f", &[]),
    ("The outline", "/", &[]),
    ("The outline", "t", &[]),
    ("The outline", "q", &[]),
    ("The page", "Home", &[]),
    ("The page", "End", &["Home"]),
    ("The page", "PgUp", &[]),
    ("The page", "PgDn", &["PgUp"]),
    ("The page", "Ctrl-←", &[]),
    ("The page", "Ctrl-→", &["Ctrl-←"]),
    ("The page", "Ctrl-↑", &[]),
    ("The page", "Ctrl-↓", &["Ctrl-↑"]),
    ("The page", "Ctrl-Home", &[]),
    ("The page", "Ctrl-End", &["Ctrl-Home"]),
    ("The page", "Shift-→", &["Home"]),
    ("The page", "Ctrl-Backspace", &[]),
    ("The page", "Ctrl-Delete", &["Home"]),
    ("The page", "Ctrl-C", &[]),
    ("The page", "Ctrl-X", &[]),
    ("The page", "Ctrl-Shift-Z", &["x", "Ctrl-Z"]),
    ("The page", "Enter", &[]),
    ("The page", "Shift-Enter", &[]),
    ("The page", "Ctrl-Alt-1", &[]),
    ("The page", "Ctrl-Alt-2", &[]),
    ("The page", "Ctrl-Alt-3", &[]),
    ("The page", "Ctrl-Alt-0", &["Ctrl-Alt-1"]),
    ("The find bar", "Enter", &[]),
    ("The find bar", "↓", &[]),
    ("The find bar", "↑", &[]),
    ("The find bar", "Ctrl-R", &[]),
    ("The find bar", "Ctrl-W", &[]),
    ("The find bar", "Alt-W", &[]),
    ("The find bar", "Ctrl-E", &[]),
    ("The find bar", "Alt-C", &[]),
    ("The corkboard", "c", &[]),
    ("Where this project is kept", "o", &[]),
    ("Where this project is kept", "s", &[]),
    ("Where this project is kept", "c", &[]),
    ("Where this project is kept", "m", &[]),
    ("Read aloud", "-", &[]),
    ("Read aloud", "+", &[]),
    ("Export results", "o", &[]),
    ("Export Commonplace", "↑", &[]),
    ("Export Commonplace", "↓", &[]),
    ("Export Commonplace", "j", &[]),
    ("Export Commonplace", "k", &[]),
    ("Export Commonplace", "Enter", &[]),
    ("Export Commonplace", "Esc", &[]),
    ("Export Markdown", "Enter", &[]),
    ("Export Markdown", "Esc", &[]),
    ("Taught words", "d", &[]),
    ("The Pomodoro pane", "Enter", &[]),
    ("The Pomodoro pane", "Space", &[]),
    ("The Pomodoro pane", "r", &["Enter"]),
    ("The Pomodoro pane", "←", &[]),
    ("The Pomodoro pane", "→", &[]),
    ("The Pomodoro pane", "h", &[]),
    ("The Pomodoro pane", "l", &[]),
    ("The Music view", "↑", &["↓"]),
    ("The Music view", "↓", &[]),
    ("The Music view", "j", &[]),
    ("The Music view", "k", &["j"]),
    ("The Music view", "Enter", &[]),
    ("The Music view", "[", &[]),
    ("The Music view", "]", &[]),
    ("The Music view", "Space", &[]),
    ("The Music view", "r", &[]),
    ("The Music view", "s", &[]),
    ("The Music view", "+", &[]),
    ("The Music view", "-", &[]),
    ("The Music view", "←", &[]),
    ("The Music view", "→", &[]),
    ("The Music view", "h", &[]),
    ("The Music view", "l", &[]),
    ("A note or scene beside", "↑", &["↓"]),
    ("A note or scene beside", "↓", &[]),
    ("A note or scene beside", "Enter", &[]),
    ("A note or scene beside", "o", &[]),
    ("A note or scene beside", "q", &[]),
    ("A note or scene beside", "Esc", &[]),
    ("Help", "↑", &[]),
    ("Help", "↓", &[]),
    ("Help", "j", &["Enter"]),
    ("Help", "k", &["Enter", "PgDn"]),
    ("Help", "Enter", &[]),
    ("Help", "→", &[]),
    ("Help", "Tab", &[]),
    ("Help", "PgDn", &[]),
    ("Help", "PgUp", &["PgDn"]),
    ("Help", "Space", &["Enter"]),
    ("Help", "Home", &["PgDn"]),
    ("Help", "End", &[]),
    ("Help", "←", &["Enter"]),
    ("Help", "h", &["Enter"]),
    ("read", "q", &[]),
    ("Help", "F1", &[]),
];

/// A desk where one section's keys are live: the music caught, the page
/// long enough to page through, a name with a note in two scenes.
fn desk_for(section: &str) -> (Desk, std::sync::mpsc::Receiver<music::Cmd>) {
    let tag = format!("keys-{}", section.replace(' ', "-").to_lowercase());
    let root = book(&tag, true);
    if section == "A note or scene beside" {
        fs::write(
            root.join("characters/wren.md"),
            "---\ntitle: Wren\n---\nA courier.\n",
        )
        .unwrap();
        // Two scenes that name her, so the note lists both.
        let one = first_scene(&root);
        fs::write(&one, "---\ntitle: \"Scene One\"\n---\n\nWren waited.\n").unwrap();
        let two = one.with_file_name("02-Scene-Two.md");
        fs::write(&two, "---\ntitle: \"Scene Two\"\n---\n\nWren again.\n").unwrap();
    }
    let parent = (section == "Where this project is kept").then(|| tempfile::tempdir().unwrap());
    let root = if let Some(parent) = &parent {
        let draft = parent.path().join("Draft");
        fs::rename(root, &draft).unwrap();
        draft
    } else {
        root
    };
    let (mut d, rx) = music_desk_at(root);
    d.app
        .commonplace
        .set_paths(d.root.join("Commonplace"), d.root.join("commonplace-cache"));
    let long: String = (1..=80)
        .map(|n| format!("Wren walked on, line {n}.\n\n"))
        .collect();
    match section {
        "Everywhere" | "The outline" => {}
        "Outline" => {
            d.press(key_named("Super+3"));
            for note in ["First note", "Second note"] {
                d.key(KeyCode::Char('n'));
                d.typed(note);
                d.key(KeyCode::Enter);
            }
        }
        "Study" => {
            use grimoire_brain::bounded_store::PagedBrain;
            use grimoire_brain::model::Place;
            let library = d.root.join("Commonplace");
            let cache = d.root.join("commonplace-cache");
            {
                let mut store = PagedBrain::open_library(&library, &cache).unwrap();
                store
                    .create_note_with_text(
                        Place::default(),
                        &format!("Which lines follow? :: {long}"),
                    )
                    .unwrap();
            }
            d.press(key_named("Super+4"));
        }
        "The page" => {
            d.key(KeyCode::Tab);
            for c in long.chars().take(2000) {
                d.app.editor.insert(c);
            }
            d.draw();
        }
        "The find bar" => {
            d.key(KeyCode::Tab);
            d.typed("the cat and the dog and the end");
            d.key(KeyCode::Home);
            d.ctrl('f');
            d.typed("the");
        }
        "The corkboard" => d.key(KeyCode::Char('b')),
        "Where this project is kept" => {
            // The project and its copy destination must be siblings.
            d.root = parent.unwrap().keep();
            d.app.books_home = d.root.join("Documents");
            fs::create_dir_all(d.app.books_home.join("Copies")).unwrap();
            d.app.open_kept();
            d.draw();
        }
        "Read aloud" => {
            d.key(KeyCode::Tab);
            d.typed("Ada opened the door.");
            d.app.start_reading();
            assert!(matches!(d.app.overlay, Overlay::Reading));
        }
        "Export Commonplace" => {
            d.press(key_named("Super+3"));
            d.menu(&["File", "Export Commonplace…"]);
            assert!(
                d.shows("Markdown files") && d.shows("WrOS library bundle"),
                "{}",
                d.rows().join("\n")
            );
        }
        "Export Markdown" => {
            d.press(key_named("Super+3"));
            d.key(KeyCode::Char('n'));
            d.typed("A note to export");
            d.key(KeyCode::Enter);
            d.press(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
            d.typed("Export Markdown");
            d.key(KeyCode::Enter);
            // Point the box at a folder inside this test's own space.
            d.press(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
            d.key(KeyCode::Backspace);
            d.typed(&d.root.join("markdown-out").display().to_string());
            assert!(d.shows("Export Markdown"), "{}", d.rows().join("\n"));
        }
        "Export results" => {
            d.app.open_export();
            d.key(KeyCode::Char('x'));
            assert!(matches!(
                d.app.overlay,
                Overlay::Export { done: Some(_), .. }
            ));
        }
        "Taught words" => {
            fs::write(d.root.join("dictionary.txt"), "Vaelthar\n").unwrap();
            d.menu(&["Settings", "Writing"]);
            d.choose("Editor");
            d.choose("Words spellcheck was taught…");
        }
        "The Pomodoro pane" => focus_on(&mut d, Focus::Clearing),
        "The Music view" => {
            focus_on(&mut d, Focus::Clearing);
            d.app.pane_mode = scene::Mode::Music;
        }
        "A note or scene beside" => {
            d.key(KeyCode::Tab);
            d.key(KeyCode::Right);
            d.ctrl('o');
            assert!(d.app.codex.is_some(), "the note opens");
            focus_on(&mut d, Focus::Codex);
        }
        "read" => {
            #[cfg(target_os = "linux")]
            {
                d.app
                    .commonplace
                    .set_epub_data_dir(d.root.join("epub-profile"));
                d.key(KeyCode::Tab);
                let epub_path = d.root.join("keys-read.epub");
                write_test_epub(
                    &epub_path,
                    "Along the Estuary",
                    "Rao, Mira",
                    "",
                    &[(
                        "ch1.xhtml",
                        "<h1>Chapter 1</h1><p>The tide turned along the estuary bank.</p>",
                    )],
                );
                open_test_epub_in_read(
                    &mut d,
                    &epub_path,
                    "Along the Estuary",
                    "Rao, Mira",
                    Some("2019"),
                    "The tide turned",
                );
                d.key(KeyCode::Char('v'));
                d.press(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
                d.press(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
            }
        }
        "Help" => d.key(KeyCode::F(1)),
        other => panic!("no desk for the section {other:?}"),
    }
    (d, rx)
}

#[test]
fn every_key_in_every_key_does_something() {
    let body = crate::help::TOPICS[crate::help::index("keys")].body;
    let documented = crate::help::table_keys(body);
    let listed: Vec<(String, String)> = EVERY_KEY
        .iter()
        .map(|(s, k, _)| (s.to_string(), k.to_string()))
        .collect();
    for key in &documented {
        assert!(
            listed.contains(key),
            "\"Every key\" lists {key:?}; add it here"
        );
    }
    for key in &listed {
        assert!(
            documented.contains(key),
            "{key:?} is here but not in \"Every key\""
        );
    }
    let mut dead = Vec::new();
    for (section, key, first) in EVERY_KEY {
        #[cfg(not(target_os = "linux"))]
        if (*section, *key) == ("read", "q") {
            continue;
        }
        let (mut d, rx) = desk_for(section);
        for k in *first {
            d.press(key_named(k));
        }
        d.app.msg.clear();
        d.draw();
        while rx.try_recv().is_ok() {}
        let before = noticed(&d);
        d.press(key_named(key));
        if noticed(&d) == before && rx.try_recv().is_err() {
            dead.push(format!("{section}: {key}"));
        }
    }
    assert!(dead.is_empty(), "these keys did nothing: {dead:#?}");
}

#[test]
fn about_says_the_version_and_who_made_it_and_links_to_the_studio() {
    let mut d = Desk::open(book("about", true), 120, 40);
    d.menu(&["Help", "About WrOS"]);
    assert!(matches!(d.app.overlay, Overlay::About));
    assert!(d.shows(&format!(
        "built on GrimoireTUI {}",
        env!("CARGO_PKG_VERSION")
    )));
    assert!(d.shows("Catfinity Studios"));
    assert!(d.shows("catfinity.com"));
    // A click on the link, and Enter, both head for the studio's site.
    let r = d.app.about_link.get();
    d.app.on_click(r.x + r.width / 2, r.y);
    assert_eq!(d.app.last_opened.as_deref(), Some("https://catfinity.com"));
    d.app.last_opened = None;
    d.key(KeyCode::Enter);
    assert_eq!(d.app.last_opened.as_deref(), Some("https://catfinity.com"));
    d.key(KeyCode::Esc);
    assert!(matches!(d.app.overlay, Overlay::None));
}

#[test]
fn about_introduces_catfinity_and_links_to_it() {
    let mut d = Desk::open(book("about-game", true), 120, 40);
    d.app.open_about();
    d.draw();
    assert!(d.shows("makers of Catfinity, an idle cat RPG"));
    assert!(d.shows("play Catfinity on iPhone & Android"));
    let r = d.app.about_game_link.get();
    d.app.on_click(r.x + r.width / 2, r.y);
    assert_eq!(
        d.app.last_opened.as_deref(),
        Some("https://catfinity.com/catfinity/")
    );
    d.app.last_opened = None;
    d.key(KeyCode::Char('c'));
    assert_eq!(
        d.app.last_opened.as_deref(),
        Some("https://catfinity.com/catfinity/")
    );
}

#[test]
fn about_fits_a_short_terminal() {
    let mut d = Desk::open(book("about-short", true), 80, 24);
    d.app.open_about();
    d.draw();
    assert!(d.shows("Catfinity Studios"));
    assert!(d.shows("esc close"), "the hint row still shows");
}

#[test]
fn about_opens_the_license_which_says_commercial_use_is_fine_with_credit() {
    let mut d = Desk::open(book("license", true), 120, 40);
    d.app.open_about();
    d.draw();
    assert!(d.shows("free for commercial use"));
    d.key(KeyCode::Char('l'));
    assert!(matches!(d.app.overlay, Overlay::Help { .. }));
    assert!(d.shows("commercial work included"));
    assert!(d.shows("Credit is required"));
    // Closing the help brings About back.
    d.key(KeyCode::Esc);
    assert!(matches!(d.app.overlay, Overlay::About));
    // Ctrl-K gets there too.
    d.key(KeyCode::Esc);
    d.app.run_action(crate::palette::Action::License);
    d.draw();
    assert!(d.shows("Credit is required"));
}

#[test]
fn donate_says_it_is_never_required_and_links_to_kofi() {
    let mut d = Desk::open(book("donate", true), 120, 40);
    d.menu(&["Help", "Donate…"]);
    assert!(matches!(d.app.overlay, Overlay::Donate));
    assert!(d.shows("never"));
    assert!(d.shows("required"));
    assert!(d.shows("appreciated"));
    assert!(d.shows("ko-fi.com/F2F21E0DK0"));
    let r = d.app.about_link.get();
    d.app.on_click(r.x + r.width / 2, r.y);
    assert_eq!(
        d.app.last_opened.as_deref(),
        Some("https://ko-fi.com/F2F21E0DK0")
    );
    // From About, `d` gets here too.
    d.key(KeyCode::Esc);
    d.app.open_about();
    d.draw();
    d.key(KeyCode::Char('d'));
    assert!(matches!(d.app.overlay, Overlay::Donate));
}

// ---- more than one book --------------------------------------------------

// Run shelf tests with a private HOME without changing another test's environment.
fn shelf_home(name: &str) -> bool {
    shelf_home_exact(&format!("ui_tests::{name}"))
}

pub(crate) fn shelf_home_exact(name: &str) -> bool {
    if std::env::var_os("GRIMOIRE_SHELF_TEST").is_some() {
        return true;
    }
    let home = tempfile::tempdir().unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("APPDATA", home.path().join(".config"))
        .env("XDG_CONFIG_HOME", home.path().join(".config"))
        .env("XDG_DATA_HOME", home.path().join(".local/share"))
        .env("GRIMOIRE_SHELF_TEST", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success() && String::from_utf8_lossy(&out.stdout).contains("running 1 test"),
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    false
}

#[test]
fn system_opening_without_the_book_fixture_isolates_recovery() {
    if !shelf_home("system_opening_without_the_book_fixture_isolates_recovery") {
        return;
    }
    let root = import_fixture("Rain", "The rain stopped.");
    let default = recovery::away::folder(&root);
    let desk = Desk::open(root, 100, 30);
    recovery::away::keep(&desk.app.project, desk.app.open.unwrap()).unwrap();
    let kept = recovery::away::folder(&desk.root);
    assert!(kept.is_dir());
    assert!(!default.exists());
    fs::remove_dir_all(kept).unwrap();
}

fn import_fixture(name: &str, text: &str) -> PathBuf {
    let root = grimoire_core::paths::home().join(name);
    fs::create_dir_all(root.join("manuscript")).unwrap();
    fs::write(root.join("manuscript/01-Scene.md"), text).unwrap();
    fs::write(root.join("novel.toml"), "title = 'A laptop book'\n").unwrap();
    root
}

fn import_snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn visit(root: &Path, dir: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                visit(root, &entry.path(), files);
            } else if entry.file_type().unwrap().is_file() {
                files.push((
                    entry.path().strip_prefix(root).unwrap().to_path_buf(),
                    fs::read(entry.path()).unwrap(),
                ));
            }
        }
    }
    let mut files = Vec::new();
    visit(root, root, &mut files);
    files.sort();
    files
}

fn laptop_import(d: &mut Desk) {
    d.menu(&["File", "Open another project…"]);
    d.choose("Import a project…");
    assert!(d.shows("A folder on this laptop"));
    d.choose("A folder on this laptop");
}

// A private backup/sync helper: log the real JSON requests and materialize a fixture.
fn drive_import_stub(d: &mut Desk, source: &Path, synced: bool) -> PathBuf {
    let dir = grimoire_core::paths::home().join("drive-stub");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("helper.py"),
        r#"import json, shutil, sys, time
from pathlib import Path
here = Path(__file__).parent
request = json.load(sys.stdin)
operation = request['operation']
if operation == 'enable':
    request['identity'] = json.loads((Path(request['project']) / '.grimoire/sync.json').read_text())
with (here / 'log').open('a') as log:
    log.write(json.dumps(request) + '\n')
if operation == 'drive-books':
    while (here / 'pause-listing').exists():
        time.sleep(0.01)
    reply = json.loads((here / 'listing.json').read_text())
elif operation == 'drive-materialize':
    source = Path(json.loads((here / 'source.json').read_text()))
    shutil.copytree(source, request['destination'])
    reply = {'ok': True, 'data': dict(configured=False, repository='', recovery_key='',
             google_connected=True, snapshots=[], notice='Checked.')}
elif operation == 'enable':
    reply = {'ok': True, 'data': {'status': 'enabled'}}
elif operation == 'sync':
    (here / 'sync-started').touch()
    while (here / 'pause-sync').exists():
        time.sleep(0.01)
    status = 'offline' if (here / 'fail-sync').exists() else 'synced'
    reply = {'ok': True, 'data': {'status': status}}
else:
    raise RuntimeError(operation)
print(json.dumps(reply))
"#,
    )
    .unwrap();
    fs::write(dir.join("source.json"), serde_json::to_vec(source).unwrap()).unwrap();
    let project_id = synced.then_some("12345678-1234-4234-8234-123456789abc");
    fs::write(
        dir.join("listing.json"),
        serde_json::to_vec(&serde_json::json!({
            "ok": true, "data": {"entries": [{
                "name": "Clip says Hello World.", "path": "drive:WrOS/Clip says Hello World.",
                "book": true, "synced": synced, "project_id": project_id
            }]}
        }))
        .unwrap(),
    )
    .unwrap();
    let backup = &mut d.app.deck.shell.backup;
    backup.status.google_connected = true;
    backup.script = Some(dir.join("helper.py"));
    backup.sync.script = Some(dir.join("helper.py"));
    dir
}

fn drive_import(d: &mut Desk) {
    d.menu(&["File", "Open another project…"]);
    d.choose("Import a project…");
    d.choose("Google Drive");
    assert!(d.shows("Reading Google Drive…"));
}

fn wait_drive_listing(d: &mut Desk) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while d.shows("Reading Google Drive…") && std::time::Instant::now() < end {
        d.app.tick_import();
        d.draw();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!d.shows("Reading Google Drive…"), "{}", d.rows().join("\n"));
}

fn drive_import_log(dir: &Path) -> Vec<serde_json::Value> {
    fs::read_to_string(dir.join("log"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn the_drive_files_page_sends_a_book_folder_to_import() {
    use crate::app::{overlays::import::ImportStage, shell::Route};
    use crate::backup_service::DriveEntry;

    if !shelf_home("the_drive_files_page_sends_a_book_folder_to_import") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
    let mut d = Desk::open(first.clone(), 80, 24);
    let stub = drive_import_stub(&mut d, &source, true);
    let mut listing: serde_json::Value =
        serde_json::from_slice(&fs::read(stub.join("listing.json")).unwrap()).unwrap();
    listing["data"]["entries"] = serde_json::json!([
        {"name": "Another book", "path": "drive:WrOS/Another book", "book": true,
         "synced": false, "project_id": null},
        listing["data"]["entries"][0].clone()
    ]);
    fs::write(
        stub.join("listing.json"),
        serde_json::to_vec(&listing).unwrap(),
    )
    .unwrap();
    d.app.open_settings();
    d.app.deck.shell.nav.open(Route::GoogleDrive);
    d.app.deck.shell.backup.status.drive_folder = "drive:WrOS/Clip says Hello World.".into();
    d.app.deck.shell.backup.status.drive_entries = vec![DriveEntry {
        path: "drive:WrOS/Clip says Hello World./manuscript".into(),
        name: "manuscript".into(),
        is_dir: true,
        ..DriveEntry::default()
    }];
    for (width, height) in [(80, 24), (170, 48)] {
        d.term = Terminal::new(TestBackend::new(width, height)).unwrap();
        d.draw();
        assert!(d.shows("Import this project…"));
        assert!(!d.shows("Copy this whole folder"));
    }
    d.choose("Import this project…");
    assert!(d.shows("Reading Google Drive…"));
    wait_drive_listing(&mut d);
    assert!(d.shows("▸ Clip says Hello World."));
    assert!(matches!(
        &d.app.overlay,
        Overlay::Import(state) if matches!(
            &state.stage,
            ImportStage::Browse { dir, .. } if dir.as_path() == Path::new("drive:WrOS")
        )
    ));
    let log = drive_import_log(&stub);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0]["operation"], "drive-books");
    assert_eq!(log[0]["folder"], "drive:WrOS");
    assert!(d.app.deck.shell.backup.form.is_none());
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    assert!(
        !crate::books::documents()
            .join("Clip says Hello World.")
            .exists()
    );
}

#[test]
fn a_synced_drive_book_imports_with_its_sync_identity() {
    if !shelf_home("a_synced_drive_book_imports_with_its_sync_identity") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
    fs::write(
        source.join(".wros-sync.json"),
        r#"{"version":1,"project_id":"12345678-1234-4234-8234-123456789abc"}"#,
    )
    .unwrap();
    let before = import_snapshot(&source);
    let mut d = Desk::open(first.clone(), 80, 24);
    let stub = drive_import_stub(&mut d, &source, true);
    // A synced child beyond the listing's 50 marker reads still keeps its identity.
    let listing = stub.join("listing.json");
    let mut reply: serde_json::Value =
        serde_json::from_slice(&fs::read(&listing).unwrap()).unwrap();
    reply["data"]["entries"][0]["project_id"] = serde_json::Value::Null;
    fs::write(listing, serde_json::to_vec(&reply).unwrap()).unwrap();
    fs::write(stub.join("pause-listing"), "").unwrap();
    drive_import(&mut d);
    d.app.tick_import();
    d.draw();
    assert!(d.shows("Reading Google Drive…"));
    fs::remove_file(stub.join("pause-listing")).unwrap();
    wait_drive_listing(&mut d);
    assert!(d.shows("project · synced"));
    assert!(!d.shows("Up one folder"));
    fs::write(stub.join("pause-sync"), "").unwrap();
    d.choose("Clip says Hello World.");
    assert!(d.shows_wrapped("Copying Clip says Hello World. from Google Drive…"));
    let started = stub.join("sync-started");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !started.exists() && std::time::Instant::now() < end {
        d.app.tick_import();
        d.draw();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(started.exists(), "{}", d.rows().join("\n"));
    d.app.tick_import();
    d.draw();
    assert!(d.shows_wrapped("Linking the project with Google Drive…"));
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    fs::remove_file(stub.join("pause-sync")).unwrap();
    wait_import(&mut d);
    let dest = crate::books::documents().join("Clip says Hello World.");
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(dest.join(".grimoire/sync.json")).unwrap()).unwrap();
    assert_eq!(
        identity,
        serde_json::json!({
            "version": 1, "project_id": "12345678-1234-4234-8234-123456789abc",
            "drive_folder": "Clip says Hello World."
        })
    );
    assert_eq!(d.app.project.root, fs::canonicalize(&dest).unwrap());
    assert!(d.shows_wrapped("and checked. Opening it."));
    let backup = &d.app.deck.shell.backup;
    assert_eq!(
        backup.sync.running,
        Some(crate::sync_service::Request::Enable {
            project: d.app.project.root.to_string_lossy().into_owned(),
        })
    );
    backup
        .sync
        .job
        .as_ref()
        .unwrap()
        .result
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap()
        .unwrap();
    let log = drive_import_log(&stub);
    assert_eq!(log.len(), 4);
    assert_eq!(log[0]["operation"], "drive-books");
    assert_eq!(log[0]["folder"], "drive:WrOS");
    assert_eq!(log[1]["operation"], "drive-materialize");
    assert_eq!(log[1]["remote"], "drive:WrOS/Clip says Hello World.");
    // Drive books are materialized in a private staging folder beside the
    // destination, then renamed into place.
    let staged = std::path::PathBuf::from(log[1]["destination"].as_str().unwrap());
    let stage_dir = staged.parent().unwrap();
    assert_eq!(
        stage_dir.parent(),
        Some(crate::books::documents().as_path())
    );
    assert!(
        stage_dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with(".wros-import-drive-")
    );
    assert_eq!(staged.file_name(), dest.file_name());
    assert!(!stage_dir.exists(), "the staging folder must be removed");
    assert_eq!(
        log[2],
        serde_json::json!({
            "operation": "sync", "project": dest.to_string_lossy(),
            "allow_deletes": false, "timeline": false
        })
    );
    assert_eq!(log[3]["operation"], "enable");
    assert_eq!(log[3]["identity"], identity);
    assert_eq!(
        log[3]["project"],
        d.app.project.root.to_string_lossy().as_ref()
    );
    assert_eq!(import_snapshot(&source), before);
    for (path, bytes) in before {
        assert_eq!(fs::read(dest.join(path)).unwrap(), bytes);
    }
}

#[test]
fn a_drive_project_that_had_a_book_file_gets_a_new_one() {
    if !shelf_home("a_drive_project_that_had_a_book_file_gets_a_new_one") {
        return;
    }
    let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
    let mut marker = serde_json::json!({
        "version": 1, "project_id": "12345678-1234-4234-8234-123456789abc", "book_file": true
    });
    // An older project stays one until the writer moves it.
    for has_book in [true, false] {
        marker["book_file"] = has_book.into();
        fs::write(source.join(".wros-sync.json"), marker.to_string()).unwrap();
        let first = import_fixture("Documents/Open", "Local words.\n");
        let mut d = Desk::open(first, 80, 24);
        drive_import_stub(&mut d, &source, true);
        drive_import(&mut d);
        wait_drive_listing(&mut d);
        d.choose("Clip says Hello World.");
        wait_import(&mut d);
        let dest = crate::books::documents().join("Clip says Hello World.");
        assert_eq!(d.app.project.root, fs::canonicalize(&dest).unwrap());
        assert_eq!(grimoire_book::store::is_there(&dest), has_book);
        assert_eq!(dest.join("typst/wros.typ").is_file(), has_book);
        drop(d);
        fs::remove_dir_all(&dest).unwrap();
    }
}

/// The writer stops it while the new project gets its book file.
#[test]
fn a_drive_import_stopped_at_its_last_step_leaves_nothing() {
    if !shelf_home("a_drive_import_stopped_at_its_last_step_leaves_nothing") {
        return;
    }
    let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
    let marker = serde_json::json!({
        "version": 1, "project_id": "12345678-1234-4234-8234-123456789abc", "book_file": true
    });
    fs::write(source.join(".wros-sync.json"), marker.to_string()).unwrap();
    let first = import_fixture("Documents/Open", "Local words.\n");
    let mut d = Desk::open(first.clone(), 80, 24);
    drive_import_stub(&mut d, &source, true);
    let (given, is_given) = std::sync::mpsc::channel();
    let (go, go_on) = std::sync::mpsc::channel();
    *crate::app::overlays::import::GIVEN.lock().unwrap() = Some((given, go_on));
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    d.choose("Clip says Hello World.");
    is_given
        .recv_timeout(std::time::Duration::from_secs(60))
        .unwrap();
    d.key(KeyCode::Esc);
    assert!(d.shows_wrapped("Stop copying? Nothing will be kept."));
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    go.send(()).unwrap();
    wait_import(&mut d);
    assert!(
        d.shows("Import stopped. Nothing was kept."),
        "{}",
        d.screen()
    );
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    let there: Vec<_> = fs::read_dir(crate::books::documents())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(there, ["Open"]);
}

#[test]
fn a_failed_first_sync_opens_the_imported_book_with_a_notice() {
    if !shelf_home("a_failed_first_sync_opens_the_imported_book_with_a_notice") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
    fs::write(
        source.join(".wros-sync.json"),
        r#"{"version":1,"project_id":"12345678-1234-4234-8234-123456789abc"}"#,
    )
    .unwrap();
    let mut d = Desk::open(first, 80, 24);
    let stub = drive_import_stub(&mut d, &source, true);
    fs::write(stub.join("fail-sync"), "").unwrap();
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    d.choose("Clip says Hello World.");
    wait_import(&mut d);
    let dest = crate::books::documents().join("Clip says Hello World.");
    assert_eq!(d.app.project.root, fs::canonicalize(&dest).unwrap());
    assert!(d.app.sync_enabled());
    let notice = "The first sync didn't finish; it runs again when the project is open.";
    assert_eq!(d.app.msg.matches(notice).count(), 1);
    assert!(matches!(
        d.app.deck.shell.backup.sync.running,
        Some(crate::sync_service::Request::Enable { .. })
    ));
}

#[test]
fn a_drive_book_already_synced_here_is_not_copied_again() {
    if !shelf_home("a_drive_book_already_synced_here_is_not_copied_again") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let local = import_fixture("Documents/Renamed", "Already here.\n");
    fs::create_dir_all(local.join(".grimoire")).unwrap();
    fs::write(local.join("novel.toml"), "title = 'My local title'\n").unwrap();
    fs::write(
        local.join(".grimoire/sync.json"),
        serde_json::to_vec(&serde_json::json!({
            "version": 1, "project_id": "87654321-4321-4321-8321-cba987654321",
            "drive_folder": "Clip says Hello World."
        }))
        .unwrap(),
    )
    .unwrap();
    let before = import_snapshot(&local);
    let mut d = Desk::open(first.clone(), 80, 24);
    let stub = drive_import_stub(&mut d, &local, true);
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    d.choose("Clip says Hello World.");
    assert!(d.shows_wrapped("My local title is already here and syncs with this Drive folder."));
    assert!(d.shows("open project"));
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    assert_eq!(import_snapshot(&local), before);
    assert!(
        !crate::books::documents()
            .join("Clip says Hello World.")
            .exists()
    );
    assert_eq!(drive_import_log(&stub).len(), 1);
    d.key(KeyCode::Esc);
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    d.choose("Clip says Hello World.");
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.root, fs::canonicalize(&local).unwrap());
    assert_eq!(drive_import_log(&stub).len(), 2);
}

#[test]
fn drive_import_without_a_marker_and_keep_both_leave_sync_off() {
    if !shelf_home("drive_import_without_a_marker_and_keep_both_leave_sync_off") {
        return;
    }
    for synced in [false, true] {
        let first = import_fixture("Documents/Open", "Local words.\n");
        let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
        // Even a stale identity copied from Drive cannot link the new copy by accident.
        fs::create_dir_all(source.join(".grimoire")).unwrap();
        fs::write(source.join(".grimoire/sync.json"), "{}").unwrap();
        if synced {
            fs::write(
                source.join(".wros-sync.json"),
                r#"{"version":1,"project_id":"12345678-1234-4234-8234-123456789abc"}"#,
            )
            .unwrap();
        }
        let local = crate::books::documents().join("Clip says Hello World.");
        if synced {
            import_fixture("Documents/Clip says Hello World.", "Keep local.\n");
        }
        let mut d = Desk::open(first, 170, 48);
        let stub = drive_import_stub(&mut d, &source, synced);
        drive_import(&mut d);
        wait_drive_listing(&mut d);
        d.choose("Clip says Hello World.");
        if synced {
            d.choose("Keep both");
        }
        wait_import(&mut d);
        let dest = if synced {
            local.with_file_name("Clip says Hello World. 2")
        } else {
            local
        };
        assert_eq!(d.app.project.root, fs::canonicalize(&dest).unwrap());
        assert!(!dest.join(".grimoire/sync.json").exists());
        assert!(d.app.deck.shell.backup.sync.job.is_none());
        assert!(
            !drive_import_log(&stub)
                .iter()
                .any(|r| matches!(r["operation"].as_str(), Some("enable" | "sync")))
        );
        fs::remove_dir_all(&dest).unwrap();
    }
}

#[test]
fn r5_keep_both_ignores_an_oversized_drive_marker() {
    if !shelf_home("r5_keep_both_ignores_an_oversized_drive_marker") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let name = "Clip says Hello World.";
    let local = import_fixture("Documents/Clip says Hello World.", "Keep these words.\n");
    let source = import_fixture("Remote/Clip says Hello World.", "New words from Drive.\n");
    let mut marker =
        r#"{"version":1,"project_id":"12345678-1234-4234-8234-123456789abc","book_file":true}"#
            .to_owned();
    marker.push_str(&" ".repeat(2 * 1024 * 1024));
    fs::write(source.join(".wros-sync.json"), marker).unwrap();
    let mut d = Desk::open(first, 170, 48);
    let _stub = drive_import_stub(&mut d, &source, true);
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    d.choose(name);
    d.choose("Keep both");
    wait_import(&mut d);
    let imported = &d.app.project.root;
    assert_ne!(imported, &local);
    assert_eq!(
        fs::read_to_string(local.join("manuscript/01-Scene.md")).unwrap(),
        "Keep these words.\n"
    );
    assert_eq!(
        fs::read_to_string(imported.join("manuscript/01-Scene.md")).unwrap(),
        "New words from Drive.\n"
    );
    assert!(!grimoire_book::store::is_there(imported));
    assert!(!d.app.sync_enabled());
}

#[test]
fn r5_keep_both_respects_a_valid_drive_book_file_marker() {
    if !shelf_home("r5_keep_both_respects_a_valid_drive_book_file_marker") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let local = import_fixture("Documents/Clip says Hello World.", "Keep these words.\n");
    let source = import_fixture("Remote/Clip says Hello World.", "New words from Drive.\n");
    fs::write(
        source.join(".wros-sync.json"),
        r#"{"version":1,"project_id":"12345678-1234-4234-8234-123456789abc","book_file":true}"#,
    )
    .unwrap();
    let mut d = Desk::open(first, 170, 48);
    let stub = drive_import_stub(&mut d, &source, true);
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    d.choose("Clip says Hello World.");
    d.choose("Keep both");
    wait_import(&mut d);
    let imported = &d.app.project.root;
    assert_eq!(
        *imported,
        fs::canonicalize(local.with_file_name("Clip says Hello World. 2")).unwrap()
    );
    assert!(grimoire_book::store::is_there(imported));
    assert_eq!(
        fs::read_to_string(imported.join("manuscript/01-Scene.md")).unwrap(),
        "New words from Drive.\n"
    );
    assert_eq!(
        fs::read_to_string(local.join("manuscript/01-Scene.md")).unwrap(),
        "Keep these words.\n"
    );
    assert!(!d.app.sync_enabled());
    assert!(
        !drive_import_log(&stub)
            .iter()
            .any(|r| matches!(r["operation"].as_str(), Some("enable" | "sync")))
    );
}

#[test]
fn merging_a_drive_book_skips_the_first_sync() {
    if !shelf_home("merging_a_drive_book_skips_the_first_sync") {
        return;
    }
    let first = import_fixture("Documents/Open", "Open words.\n");
    let local = import_fixture("Documents/Clip says Hello World.", "Local words.\n");
    let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
    fs::write(
        source.join(".wros-sync.json"),
        r#"{"version":1,"project_id":"12345678-1234-4234-8234-123456789abc"}"#,
    )
    .unwrap();
    let mut d = Desk::open(first, 80, 24);
    let stub = drive_import_stub(&mut d, &source, true);
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    d.choose("Clip says Hello World.");
    d.choose("Merge");
    wait_import(&mut d);
    assert_eq!(d.app.project.root, fs::canonicalize(&local).unwrap());
    assert!(matches!(d.app.overlay, Overlay::Conflicts { .. }));
    let log = drive_import_log(&stub);
    assert_eq!(log.len(), 2);
    assert_eq!(log[1]["operation"], "drive-materialize");
}

#[test]
fn import_links_unlinked_drive_and_keeps_listing_failures_visible() {
    if !shelf_home("import_links_unlinked_drive_and_keeps_listing_failures_visible") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let mut d = Desk::open(first, 80, 24);
    d.menu(&["File", "Open another project…"]);
    d.choose("Import a project…");
    assert!(d.shows("Google Drive · link it in Settings first"));
    d.key(KeyCode::Enter);
    assert_eq!(
        d.app.deck.shell.nav.current(),
        crate::app::shell::Route::GoogleAccount
    );
    d.app.overlay = Overlay::None;
    d.app.deck.shell.backup.job = None;
    let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
    let stub = drive_import_stub(&mut d, &source, true);
    fs::write(
        stub.join("listing.json"),
        r#"{"ok":false,"error":"Google Drive could not be reached."}"#,
    )
    .unwrap();
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    assert!(d.shows("Google Drive could not be reached."));
    d.draw();
    assert!(d.shows("Google Drive could not be reached."));
    assert!(
        !crate::books::documents()
            .join("Clip says Hello World.")
            .exists()
    );
    assert_eq!(drive_import_log(&stub).len(), 1);
}

#[test]
fn drive_import_browses_remote_folders_and_goes_up_without_local_paths() {
    if !shelf_home("drive_import_browses_remote_folders_and_goes_up_without_local_paths") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let source = import_fixture("Remote/Clip says Hello World.", "Drive words.\n");
    let mut d = Desk::open(first, 80, 24);
    let stub = drive_import_stub(&mut d, &source, false);
    let listing = serde_json::json!({
        "ok": true, "data": {"entries": [{
            "name": "Library", "path": "drive:WrOS/Library", "book": false,
            "synced": false, "project_id": null
        }]}
    });
    fs::write(
        stub.join("listing.json"),
        serde_json::to_vec(&listing).unwrap(),
    )
    .unwrap();
    drive_import(&mut d);
    wait_drive_listing(&mut d);
    assert!(d.shows("Library · folder"));
    assert!(!d.shows("Up one folder"));
    d.choose("Library");
    assert!(d.shows("Reading Google Drive…"));
    wait_drive_listing(&mut d);
    assert!(d.shows("WrOS/Library"));
    assert!(d.shows("Up one folder"));
    d.choose("Up one folder");
    wait_drive_listing(&mut d);
    assert!(!d.shows("Up one folder"));
    let log = drive_import_log(&stub);
    assert_eq!(log.len(), 3);
    assert_eq!(log[1]["folder"], "drive:WrOS/Library");
    assert_eq!(log[2]["folder"], "drive:WrOS");
    assert!(!crate::books::documents().join("Library").exists());
}

fn wait_import(d: &mut Desk) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < end {
        d.app.tick_import();
        d.draw();
        if !d.shows("Copying ") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("import did not finish:\n{}", d.rows().join("\n"));
}

type UsbRequests = std::sync::Arc<std::sync::Mutex<Vec<wros_sys::Request>>>;

fn wait_usb(d: &mut Desk, ready: impl Fn(&Desk) -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while std::time::Instant::now() < end {
        d.app.tick_import();
        d.app.tick_deck();
        d.draw();
        if ready(d) {
            return;
        }
        std::thread::yield_now();
    }
    panic!("USB request did not finish:\n{}", d.rows().join("\n"));
}

fn usb_sources(
    d: &mut Desk,
    mount: &Path,
    mount_gate: Option<std::sync::mpsc::Receiver<()>>,
) -> UsbRequests {
    let requests = install_usb(d, mount, mount_gate);
    d.menu(&["File", "Open another project…"]);
    d.choose("Import a project…");
    wait_usb(d, |d| d.shows("USB stick \"BOOKS\""));
    requests
}

fn install_usb(
    d: &mut Desk,
    mount: &Path,
    mount_gate: Option<std::sync::mpsc::Receiver<()>>,
) -> UsbRequests {
    use std::sync::{Arc, Mutex};
    use wros_sys::{Backend, ImportStick, Reply, Request, Simulated};

    struct UsbBackend {
        inner: Simulated,
        requests: UsbRequests,
        mount_gate: Option<std::sync::mpsc::Receiver<()>>,
    }
    impl Backend for UsbBackend {
        fn request(&mut self, request: Request) -> anyhow::Result<Reply> {
            self.requests.lock().unwrap().push(request.clone());
            if matches!(&request, Request::MountImportMedia(_))
                && let Some(gate) = self.mount_gate.take()
            {
                gate.recv_timeout(std::time::Duration::from_secs(60))
                    .unwrap();
            }
            self.inner.request(request)
        }
        fn simulated(&self) -> bool {
            true
        }
    }
    let requests = Arc::new(Mutex::new(Vec::new()));
    let mut backend = Simulated::laptop();
    backend.import_media = vec![
        ImportStick {
            device: "/dev/sdb1".into(),
            label: "BOOKS".into(),
            mount: Some(mount.to_string_lossy().into_owned()),
        },
        ImportStick {
            device: "/dev/sdc1".into(),
            label: String::new(),
            mount: Some(mount.to_string_lossy().into_owned()),
        },
    ];
    d.app.deck.use_test_backend(Box::new(UsbBackend {
        inner: backend,
        requests: requests.clone(),
        mount_gate,
    }));
    requests
}

#[test]
fn a_usb_stick_is_listed_by_label_and_unmounted_when_import_closes() {
    if !shelf_home("a_usb_stick_is_listed_by_label_and_unmounted_when_import_closes") {
        return;
    }
    use wros_sys::Request;

    let first = import_fixture("Documents/Open", "Local words.\n");
    let source = import_fixture("Stick/Book", "USB words.\n");
    let mut d = Desk::open(first, 80, 24);
    let requests = usb_sources(&mut d, source.parent().unwrap(), None);
    assert!(d.shows("USB stick \"BOOKS\""));
    d.choose("USB stick \"BOOKS\"");
    wait_usb(&mut d, |d| d.shows("Book · project"));
    assert!(d.shows("Book · project"));
    assert!(
        !d.shows("Up one folder"),
        "the mount point is the browser's top"
    );
    d.keys(&[KeyCode::Esc, KeyCode::Esc]);
    wait_usb(&mut d, |d| {
        !d.app.deck.busy
            && requests
                .lock()
                .unwrap()
                .contains(&Request::UnmountImportMedia)
    });
    for _ in 0..3 {
        d.app.tick_import();
        d.app.tick_deck();
    }
    assert_eq!(
        *requests.lock().unwrap(),
        vec![
            Request::ListImportMedia,
            Request::MountImportMedia("/dev/sdb1".into()),
            Request::UnmountImportMedia,
        ]
    );
}

#[test]
fn a_usb_import_unmounts_after_opening_the_copy_or_replacing_the_overlay() {
    if !shelf_home("a_usb_import_unmounts_after_opening_the_copy_or_replacing_the_overlay") {
        return;
    }
    use wros_sys::Request;

    let source = import_fixture("Stick/Book", "USB words.\n");
    let before = import_snapshot(&source);
    for copy in [false, true] {
        let first = import_fixture("Documents/Open", "Local words.\n");
        let mut d = Desk::open(first, 80, 24);
        let requests = usb_sources(&mut d, source.parent().unwrap(), None);
        d.choose("USB stick \"BOOKS\"");
        wait_usb(&mut d, |d| d.shows("Book · project"));
        if copy {
            d.choose("Book");
            assert!(d.shows_wrapped("Copying A laptop book from BOOKS…"));
            assert!(
                !requests
                    .lock()
                    .unwrap()
                    .contains(&Request::UnmountImportMedia)
            );
            wait_import(&mut d);
            assert_eq!(
                d.app.project.root,
                fs::canonicalize(crate::books::documents().join("Book")).unwrap()
            );
            assert!(d.shows_wrapped("and checked. Opening it."));
        } else {
            d.app.overlay = Overlay::Books { sel: 0 };
        }
        wait_usb(&mut d, |d| {
            !d.app.deck.busy
                && requests
                    .lock()
                    .unwrap()
                    .contains(&Request::UnmountImportMedia)
        });
        assert_eq!(import_snapshot(&source), before);
    }
}

#[test]
fn opening_another_usb_stick_unmounts_the_first() {
    if !shelf_home("opening_another_usb_stick_unmounts_the_first") {
        return;
    }
    use wros_sys::Request;

    let first = import_fixture("Documents/Open", "Local words.\n");
    let source = import_fixture("Stick/Book", "USB words.\n");
    let mut d = Desk::open(first, 80, 24);
    let requests = usb_sources(&mut d, source.parent().unwrap(), None);
    d.choose("USB stick \"BOOKS\"");
    wait_usb(&mut d, |d| d.shows("Book · project"));
    d.keys(&[KeyCode::Esc, KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
    wait_usb(&mut d, |d| d.shows("Book · project"));
    assert_eq!(
        *requests.lock().unwrap(),
        vec![
            Request::ListImportMedia,
            Request::MountImportMedia("/dev/sdb1".into()),
            Request::UnmountImportMedia,
            Request::MountImportMedia("/dev/sdc1".into()),
        ]
    );
    d.keys(&[KeyCode::Esc, KeyCode::Esc]);
    wait_usb(&mut d, |d| {
        !d.app.deck.busy
            && requests
                .lock()
                .unwrap()
                .iter()
                .filter(|request| **request == Request::UnmountImportMedia)
                .count()
                == 2
    });
}

#[cfg(target_os = "linux")]
#[test]
fn a_usb_mount_that_finishes_behind_help_still_opens_the_epub_browser() {
    if !shelf_home("a_usb_mount_that_finishes_behind_help_still_opens_the_epub_browser") {
        return;
    }
    use wros_sys::Request;

    let first = import_fixture(
        "Documents/Open",
        "Local words.
",
    );
    let stick = grimoire_core::paths::home().join("Stick");
    fs::create_dir_all(&stick).unwrap();
    fs::write(stick.join("Tide.epub"), b"not read until chosen").unwrap();
    let mut d = Desk::open(first, 100, 30);
    let (send, gate) = std::sync::mpsc::channel();
    let requests = install_usb(&mut d, &stick, Some(gate));
    d.menu(&["Tools", "Notes", "read"]);
    d.menu(&["File", "Add an EPUB…"]);
    wait_usb(&mut d, |d| d.shows("USB stick \"BOOKS\""));
    d.choose("USB stick \"BOOKS\"");
    wait_usb(&mut d, |_| {
        requests
            .lock()
            .unwrap()
            .contains(&Request::MountImportMedia("/dev/sdb1".into()))
    });
    d.key(KeyCode::F(1));
    assert!(matches!(d.app.overlay, Overlay::Help { .. }));
    send.send(()).unwrap();
    wait_usb(&mut d, |d| {
        matches!(&d.app.overlay, Overlay::Help { back: Some(back), .. }
            if matches!(back.as_ref(), Overlay::Import(picker)
                if matches!(picker.stage, crate::app::overlays::import::ImportStage::Browse { .. })))
    });
    d.key(KeyCode::Esc);
    wait_usb(&mut d, |d| d.shows("Tide.epub"));
}

#[test]
fn closing_import_while_a_usb_mount_is_pending_unmounts_its_late_reply() {
    if !shelf_home("closing_import_while_a_usb_mount_is_pending_unmounts_its_late_reply") {
        return;
    }
    use wros_sys::Request;

    let first = import_fixture("Documents/Open", "Local words.\n");
    let source = import_fixture("Stick/Book", "USB words.\n");
    let mut d = Desk::open(first, 80, 24);
    let (send, gate) = std::sync::mpsc::channel();
    let requests = usb_sources(&mut d, source.parent().unwrap(), Some(gate));
    d.choose("USB stick \"BOOKS\"");
    wait_usb(&mut d, |_| {
        requests
            .lock()
            .unwrap()
            .contains(&Request::MountImportMedia("/dev/sdb1".into()))
    });
    d.keys(&[KeyCode::Esc, KeyCode::Esc]);
    send.send(()).unwrap();
    wait_usb(&mut d, |d| {
        !d.app.deck.busy
            && requests
                .lock()
                .unwrap()
                .contains(&Request::UnmountImportMedia)
    });
    assert!(matches!(d.app.overlay, Overlay::Books { .. }));
}

#[test]
fn a_laptop_book_is_copied_into_documents_checked_and_opened() {
    if !shelf_home("a_laptop_book_is_copied_into_documents_checked_and_opened") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let source = import_fixture("Laptop/Café says Hello World.", "Incoming words.\n");
    fs::create_dir_all(source.join("notes/nested")).unwrap();
    fs::write(source.join("notes/nested/é.txt"), "Notes from the laptop.").unwrap();
    let before = import_snapshot(&source);
    let dest = crate::books::documents().join("Café says Hello World.");
    let mut d = Desk::open(first, 80, 24);
    laptop_import(&mut d);
    d.choose("Laptop");
    assert!(d.shows("Café says Hello World."));
    assert!(d.shows("· project"));
    d.key(KeyCode::Enter);
    assert!(d.shows_wrapped("Copying A laptop book from this laptop…"));
    d.key(KeyCode::F(1));
    d.key(KeyCode::F(1));
    assert!(d.shows_wrapped("Copying A laptop book from this laptop…"));
    wait_import(&mut d);
    assert!(d.shows_wrapped(&format!(
        "Copied to {} and checked. Opening it.",
        crate::books::pretty(&dest)
    )));
    assert_eq!(d.app.project.root, fs::canonicalize(&dest).unwrap());
    for (path, bytes) in &before {
        assert_eq!(&fs::read(dest.join(path)).unwrap(), bytes);
    }
    assert_eq!(import_snapshot(&source), before);
    assert!(d.app.shelf_rows().iter().any(|row| {
        matches!(row, ShelfRow::Book(book, true) if book.root == d.app.project.root)
    }));
}

#[test]
fn a_folder_that_is_not_a_book_opens_instead_of_importing() {
    if !shelf_home("a_folder_that_is_not_a_book_opens_instead_of_importing") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    import_fixture("Laptop/Book", "Incoming words.\n");
    fs::create_dir_all(grimoire_core::paths::home().join("Laptop/Empty")).unwrap();
    import_fixture("Laptop/.hidden", "Hidden words.\n");
    fs::write(
        grimoire_core::paths::home().join("Laptop/draft.md"),
        "Draft",
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        grimoire_core::paths::home().join("Laptop/Book"),
        grimoire_core::paths::home().join("Laptop/Link"),
    )
    .unwrap();
    let mut d = Desk::open(first.clone(), 80, 24);
    laptop_import(&mut d);
    assert!(!d.shows("Up one folder"));
    d.choose("Laptop");
    assert!(d.shows("Up one folder"));
    assert!(!d.shows(".hidden"));
    assert!(!d.shows("draft.md"));
    assert!(!d.shows("Link"));
    let rows = d.rows();
    assert!(
        rows.iter().position(|r| r.contains("Book")).unwrap()
            < rows.iter().position(|r| r.contains("Empty")).unwrap()
    );
    d.choose("Empty");
    assert!(d.shows("Up one folder"));
    assert!(!d.shows("Copying "));
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    assert!(!crate::books::documents().join("Empty").exists());
    d.key(KeyCode::Enter);
    assert!(d.shows("Book"));
}

#[test]
fn the_same_book_offers_replace_merge_keep_both_and_cancel() {
    if !shelf_home("the_same_book_offers_replace_merge_keep_both_and_cancel") {
        return;
    }
    for (choice, label) in ["Replace", "Merge", "Keep both", "Cancel"]
        .iter()
        .enumerate()
    {
        let first = import_fixture("Documents/Open", "Open words.\n");
        let local = import_fixture(&format!("Documents/Book {choice}"), "Local words.\n");
        let source = import_fixture(&format!("Laptop/Book {choice}"), "Incoming words.\n");
        fs::write(local.join("novel.toml"), "title = 'Local title'\n").unwrap();
        let before = import_snapshot(&source);
        let old = import_snapshot(&local);
        let mut d = Desk::open(first, 80, 24);
        laptop_import(&mut d);
        d.choose("Laptop");
        d.choose(&format!("Book {choice}"));
        for (width, height) in [(80, 24), (170, 48)] {
            d.term = Terminal::new(TestBackend::new(width, height)).unwrap();
            d.draw();
            for text in [
                "Replace",
                "Merge",
                "Keep both",
                "Cancel",
                "Newest here:",
                "Newest incoming:",
            ] {
                assert!(d.shows(text), "missing {text}:\n{}", d.rows().join("\n"));
            }
        }
        d.choose(label);
        if *label != "Cancel" {
            assert!(d.shows("Copying "));
            wait_import(&mut d);
        }
        match *label {
            "Replace" => {
                let saved = local.with_file_name(format!(
                    "Book {choice} (replaced {})",
                    chrono::Local::now().format("%-d %b")
                ));
                assert_eq!(import_snapshot(&saved), old);
                assert_eq!(
                    fs::read_to_string(local.join("manuscript/01-Scene.md")).unwrap(),
                    "Incoming words.\n"
                );
                assert_eq!(d.app.project.root, fs::canonicalize(&local).unwrap());
            }
            "Merge" => {
                assert!(matches!(d.app.overlay, Overlay::Conflicts { .. }));
                assert_eq!(d.app.conflicts().len(), 1);
                assert_eq!(
                    fs::read_to_string(local.join("manuscript/01-Scene.md")).unwrap(),
                    "Local words.\n"
                );
                let copy = &d.app.project.nodes[d.app.conflicts()[0]].path;
                assert_eq!(fs::read_to_string(copy).unwrap(), "Incoming words.\n");
                assert!(d.app.msg.contains("novel.toml"));
                assert!(d.shows("novel.toml"));
                assert_eq!(d.app.project.root, fs::canonicalize(&local).unwrap());
            }
            "Keep both" => {
                let dest = local.with_file_name(format!("Book {choice} 2"));
                assert_eq!(import_snapshot(&local), old);
                assert_eq!(d.app.project.root, fs::canonicalize(&dest).unwrap());
                assert_eq!(
                    fs::read_to_string(dest.join("manuscript/01-Scene.md")).unwrap(),
                    "Incoming words.\n"
                );
            }
            "Cancel" => {
                assert_eq!(import_snapshot(&local), old);
                assert!(!local.with_file_name(format!("Book {choice} 2")).exists());
            }
            _ => unreachable!(),
        }
        assert_eq!(import_snapshot(&source), before);
    }
}

#[test]
fn importing_the_open_book_says_it_is_already_here() {
    if !shelf_home("importing_the_open_book_says_it_is_already_here") {
        return;
    }
    let first = import_fixture("Documents/Open", "Open words.\n");
    let mut d = Desk::open(first.clone(), 80, 24);
    laptop_import(&mut d);
    d.choose("Documents");
    d.choose("Open");
    assert!(d.shows("This project is already open here."));
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    assert!(!crate::books::documents().join("Open 2").exists());

    let source = import_fixture("Laptop/Renamed", "Incoming words.\n");
    for root in [&first, &source] {
        fs::create_dir_all(root.join(".grimoire")).unwrap();
        fs::write(
            root.join(".grimoire/sync.json"),
            r#"{"project_id":"12345678-1234-4234-8234-123456789abc"}"#,
        )
        .unwrap();
    }
    d.key(KeyCode::Esc);
    laptop_import(&mut d);
    d.choose("Laptop");
    d.choose("Renamed");
    assert!(d.shows("This project is already open here."));
    assert!(!crate::books::documents().join("Renamed").exists());
}

#[test]
fn escape_while_copying_asks_then_leaves_nothing() {
    if !shelf_home("escape_while_copying_asks_then_leaves_nothing") {
        return;
    }
    let first = import_fixture("Documents/Open", "Open words.\n");
    let source = import_fixture("Laptop/Large", "Incoming words.\n");
    fs::File::create(source.join("large.bin"))
        .unwrap()
        .set_len(256 * 1024 * 1024)
        .unwrap();
    let mut d = Desk::open(first.clone(), 80, 24);
    laptop_import(&mut d);
    d.choose("Laptop");
    d.choose("Large");
    d.key(KeyCode::Esc);
    assert!(d.shows_wrapped("Stop copying? Nothing will be kept."));
    d.key(KeyCode::Enter); // The safe default keeps copying.
    assert!(d.shows("Copying "));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    wait_import(&mut d);
    assert!(d.shows("Import stopped. Nothing was kept."));
    assert!(!crate::books::documents().join("Large").exists());
    assert!(
        fs::read_dir(crate::books::documents())
            .unwrap()
            .all(|entry| {
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".wros-")
            })
    );
    assert_eq!(
        fs::metadata(source.join("large.bin")).unwrap().len(),
        256 * 1024 * 1024
    );
    assert_eq!(
        fs::read_to_string(source.join("manuscript/01-Scene.md")).unwrap(),
        "Incoming words.\n"
    );
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
}

#[test]
fn a_failed_laptop_import_keeps_the_error_on_screen() {
    if !shelf_home("a_failed_laptop_import_keeps_the_error_on_screen") {
        return;
    }
    let first = import_fixture("Documents/Open", "Open words.\n");
    let source = import_fixture("Laptop/Missing", "Incoming words.\n");
    let mut d = Desk::open(first.clone(), 80, 24);
    laptop_import(&mut d);
    d.choose("Laptop");
    // The source disappears after listing it, before starting the copy.
    let moved = source.with_file_name("Moved");
    fs::rename(&source, &moved).unwrap();
    d.key(KeyCode::Enter);
    wait_import(&mut d);
    assert!(matches!(d.app.overlay, Overlay::Import(_)));
    assert!(d.shows_wrapped("Project import failed: not a project:"));
    d.draw();
    assert!(d.shows_wrapped("Project import failed: not a project:"));
    assert!(!crate::books::documents().join("Missing").exists());
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    assert_eq!(
        fs::read_to_string(moved.join("manuscript/01-Scene.md")).unwrap(),
        "Incoming words.\n"
    );
}

#[test]
fn the_shelf_lists_every_book_in_documents_without_typing() {
    if !shelf_home("the_shelf_lists_every_book_in_documents_without_typing") {
        return;
    }
    let documents = crate::books::documents();
    let first = documents.join("Grimoire");
    fs::create_dir_all(&first).unwrap();
    project::scaffold(&first).unwrap();
    let copies = grimoire_core::shelf::copies_dir(&documents);
    fs::create_dir_all(&copies).unwrap();
    fs::write(copies.join("Ash 2026-11-16.zip"), "a copy").unwrap();
    let clip = documents.join("WrOS/Clip says Hello World.");
    fs::create_dir_all(clip.join("manuscript")).unwrap();
    fs::write(clip.join("manuscript/01-Scene.md"), "Hello, world.\n").unwrap();
    let mut d = Desk::open(first, 80, 24);
    let state = grimoire_core::paths::home().join("state.toml");
    d.app.state_file = Some(state.clone());
    assert!(crate::books::recent(&state).is_empty());
    assert!(!clip.join(".grimoire").exists());
    d.menu(&["File", "Open another project…"]);
    for (width, height) in [(80, 24), (170, 48)] {
        d.term = Terminal::new(TestBackend::new(width, height)).unwrap();
        d.draw();
        assert!(d.shows("YOUR PROJECTS"));
        for text in [
            "Clip says Hello World.",
            "Import a project…",
            "New project…",
        ] {
            assert!(d.shows(text), "missing {text}:\n{}", d.rows().join("\n"));
        }
        assert!(
            d.rows()
                .iter()
                .any(|r| r.contains("Grimoire") && r.contains("open now"))
        );
        assert!(!d.shows("A project in another folder"));
        assert!(!d.shows("Bring in a draft"));
        assert!(!d.shows("Copies"));
    }
    assert!(d.shows(&crate::books::pretty(&clip)));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.root, fs::canonicalize(&clip).unwrap());
    assert_eq!(d.app.project.meta.title, "Clip says Hello World.");
}

#[test]
fn the_shelf_orders_documents_by_recent_then_title_and_keeps_outside_books() {
    if !shelf_home("the_shelf_orders_documents_by_recent_then_title_and_keeps_outside_books") {
        return;
    }
    let documents = crate::books::documents();
    let make = |name: &str| {
        let root = grimoire_core::paths::home().join(name);
        fs::create_dir_all(root.join("manuscript")).unwrap();
        fs::canonicalize(root).unwrap()
    };
    let open = make("Documents/Open");
    fs::write(
        open.join("novel.toml"),
        "title = 'This open book has a title longer than the shelf column'\n",
    )
    .unwrap();
    let recent = make("Documents/Zulu");
    let alpha = make("Documents/Folder");
    fs::write(alpha.join("novel.toml"), "title = 'alpha'\n").unwrap();
    let cafe = make("Documents/WrOS/Café says Hello World.");
    let outside = make("Elsewhere/Outside");
    let older = make("Elsewhere/Older");
    make("Documents/.hidden/Secret");
    make("Documents/a/b/c/Too deep");
    fs::create_dir_all(documents.join("Notes")).unwrap();
    let state = grimoire_core::paths::home().join("state.toml");
    for root in [&recent, &older, &open, &outside] {
        crate::books::remember(&state, root);
    }
    let mut d = Desk::open(open.clone(), 80, 24);
    d.app.state_file = Some(state);
    let rows = d.app.shelf_rows();
    let books: Vec<(&Path, bool)> = rows
        .iter()
        .filter_map(|row| match row {
            ShelfRow::Book(book, open) => Some((book.root.as_path(), *open)),
            _ => None,
        })
        .collect();
    assert_eq!(
        books,
        vec![
            (open.as_path(), true),
            (recent.as_path(), false),
            (alpha.as_path(), false),
            (cafe.as_path(), false),
            (outside.as_path(), false),
            (older.as_path(), false),
        ]
    );
    assert!(matches!(rows.get(6), Some(ShelfRow::OpenCopy)));
    assert!(matches!(rows.get(7), Some(ShelfRow::Import)));
    assert!(matches!(rows.get(8), Some(ShelfRow::NewBook)));
    assert_eq!(rows.len(), 9);
    assert!(matches!(&rows[2], ShelfRow::Book(book, false) if book.title == "alpha"));
    d.menu(&["File", "Open another project…"]);
    assert!(d.shows("open now"));
}

#[test]
fn the_shelf_scrolls_to_import_and_new_book_with_arrow_keys() {
    if !shelf_home("the_shelf_scrolls_to_import_and_new_book_with_arrow_keys") {
        return;
    }
    let documents = crate::books::documents();
    for i in 0..20 {
        fs::create_dir_all(documents.join(format!("Book {i:02}/manuscript"))).unwrap();
    }
    let mut d = Desk::open(documents.join("Book 00"), 80, 24);
    d.menu(&["File", "Open another project…"]);
    for _ in 0..19 {
        d.key(KeyCode::Down);
    }
    assert!(d.shows("▸ Book 19"));
    d.key(KeyCode::Down);
    assert!(d.shows("▸ Open a copy…"));
    d.key(KeyCode::Down);
    assert!(d.shows("▸ Import a project…"));
    d.key(KeyCode::Down);
    assert!(d.shows("▸ New project…"));
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::NewBook { .. }));
}

#[test]
fn a_new_book_from_the_menu_saves_this_one_and_opens_the_new_one() {
    if !shelf_home("a_new_book_from_the_menu_saves_this_one_and_opens_the_new_one") {
        return;
    }
    let first = book("book-first", true);
    let scene = first_scene(&first);
    let state = first.with_extension("state.toml");
    let name = format!("grimoire-ui-book-second-{}", std::process::id());
    let second = first.parent().unwrap().join(&name);
    let _ = fs::remove_dir_all(&second);
    let mut d = Desk::open(first.clone(), 120, 35);
    d.app.state_file = Some(state.clone());
    d.key(KeyCode::Tab);
    d.typed("Words from the first book");
    d.menu(&["File", "New project…"]);
    assert!(d.shows("START A NEW PROJECT"));
    // Typing is typing here: ? and q are letters.
    d.typed("?q");
    assert!(matches!(d.app.overlay, Overlay::NewBook { .. }));
    d.key(KeyCode::Backspace);
    d.key(KeyCode::Backspace);
    d.typed(&name);
    assert!(d.shows("It'll live in"), "says where before it makes it");
    d.key(KeyCode::Enter);

    assert_eq!(d.app.project.root, fs::canonicalize(&second).unwrap());
    assert!(second.join("manuscript").is_dir());
    assert!(d.status().contains("is ready"), "{}", d.status());
    assert!(
        fs::read_to_string(&scene)
            .unwrap()
            .contains("Words from the first book"),
        "the first book was saved before it was put away"
    );
    let remembered = fs::read_to_string(&state).unwrap();
    assert!(remembered.starts_with(&format!("last = \"{}\"", d.app.project.root.display())));

    // And back again, from Open another book.
    d.menu(&["File", "Open another project…"]);
    assert!(d.shows("YOUR PROJECTS"));
    let at = d
        .app
        .shelf_rows()
        .iter()
        .position(|row| matches!(row, ShelfRow::Book(book, false) if book.root == first))
        .unwrap();
    for _ in 0..at {
        d.key(KeyCode::Down);
    }
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.root, fs::canonicalize(&first).unwrap());
    assert!(d.status().contains("opened"), "{}", d.status());
    let _ = fs::remove_dir_all(&second);
    let _ = fs::remove_file(&state);
}

#[test]
fn a_book_is_deleted_from_open_another_book_after_saying_so() {
    if !shelf_home("a_book_is_deleted_from_open_another_book_after_saying_so") {
        return;
    }
    let shelf = crate::books::documents();
    fs::create_dir_all(&shelf).unwrap();
    let make = |name: &str| {
        let p = shelf.join(name);
        fs::create_dir_all(&p).unwrap();
        project::scaffold(&p).unwrap();
        fs::canonicalize(&p).unwrap()
    };
    let (novel, other) = (make("Novel"), make("Other Book"));
    let demo = shelf.join("Tutorial-1");
    grimoire_core::tutorial::create_demo(&demo).unwrap();
    let demo = fs::canonicalize(&demo).unwrap();
    let state = shelf.join("state.toml");
    for p in [&other, &demo, &novel] {
        crate::books::remember(&state, p);
    }
    let mut d = Desk::open(novel.clone(), 100, 30);
    d.app.state_file = Some(state.clone());
    d.app.run_action(palette::Action::OpenBook);
    d.draw();
    assert!(
        d.shows("Tutorial-1 · tutorial demo"),
        "{}",
        d.rows().join("\n")
    );
    assert!(d.shows("open now"));
    assert!(!d.shows("x delete"));
    for key in [KeyCode::Char('x'), KeyCode::Delete] {
        d.key(key);
        assert!(matches!(d.app.overlay, Overlay::Books { .. }));
        assert!(novel.join("manuscript").is_dir());
        assert!(d.app.msg.contains("the project you have open"));
    }

    // The demo book: Enter keeps it; Delete it, then Enter, deletes it.
    let at = d
        .app
        .shelf_rows()
        .iter()
        .position(|row| matches!(row, ShelfRow::Book(book, false) if book.root == demo))
        .unwrap();
    d.app.overlay = Overlay::Books { sel: at };
    d.draw();
    assert!(d.shows("x delete"));
    d.key(KeyCode::Char('x'));
    assert!(d.shows("DELETE THIS PROJECT?"), "{}", d.rows().join("\n"));
    assert!(d.shows("can't be undone"));
    d.key(KeyCode::Enter);
    assert!(demo.exists(), "Enter on Keep it keeps it");
    assert!(matches!(d.app.overlay, Overlay::Books { .. }));
    d.key(KeyCode::Char('x'));
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    assert!(!demo.exists(), "{}", d.app.msg);
    assert!(d.app.msg.contains("deleted Tutorial-1"), "{}", d.app.msg);
    assert!(!fs::read_to_string(&state).unwrap().contains("Tutorial-1"));
    assert!(fs::read_dir(&shelf).unwrap().all(|e| {
        !e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".deleting")
    }));

    // A real book also needs its folder's name typed.
    let at = d
        .app
        .shelf_rows()
        .iter()
        .position(|row| matches!(row, ShelfRow::Book(book, false) if book.root == other))
        .unwrap();
    d.app.overlay = Overlay::Books { sel: at };
    d.draw();
    d.key(KeyCode::Char('x'));
    assert!(
        d.shows("Type Other Book to delete it"),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    assert!(other.exists(), "not without the name");
    d.typed("Other Book");
    d.key(KeyCode::Enter);
    assert!(!other.exists(), "{}", d.app.msg);

    // The open book is never deleted.
    d.app.overlay = Overlay::DeleteBook {
        root: novel.clone(),
        typed: "Novel".into(),
        yes: true,
        back: 0,
    };
    d.key(KeyCode::Enter);
    assert!(novel.join("manuscript").is_dir());
    assert!(
        d.app.msg.contains("the project you have open"),
        "{}",
        d.app.msg
    );
    let _ = fs::remove_dir_all(&shelf);
}

#[test]
fn a_new_book_never_lands_in_a_folder_with_other_things_in_it() {
    let first = book("book-taken", true);
    let name = format!("grimoire-ui-taken-folder-{}", std::process::id());
    let taken = first.parent().unwrap().join(&name);
    fs::create_dir_all(&taken).unwrap();
    fs::write(taken.join("shopping.txt"), "eggs").unwrap();
    let mut d = Desk::open(first.clone(), 120, 35);
    d.app.run_action(palette::Action::NewBook);
    d.typed(&name);
    assert!(
        d.shows("That folder is there already") && d.shows("things in it."),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.root, first, "still the same book");
    assert!(!taken.join("manuscript").exists());
    let _ = fs::remove_dir_all(&taken);
}

#[test]
fn a_draft_brought_in_becomes_a_book_split_at_its_chapters() {
    if !shelf_home("a_draft_brought_in_becomes_a_book_split_at_its_chapters") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let dir = grimoire_core::paths::home().join("Drafts");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("Winter draft.md");
    fs::write(
        &file,
        concat!(
            "---\ntitle: Wolf Winter\n---\n\nWolf Winter\nby Sam\n\n",
            "# Chapter One\n\nThe snow came early.\n\n***\n\nNobody left the valley.\n\n",
            "# Chapter Two\n\nThaw.\n\nTHE END\n",
        ),
    )
    .unwrap();
    let before = import_snapshot(&dir);
    let taken = crate::books::documents().join("Winter draft");
    fs::create_dir_all(&taken).unwrap();
    fs::write(taken.join("shopping.txt"), "eggs").unwrap();
    let mut d = Desk::open(first.clone(), 80, 24);
    d.menu(&["File", "Open another project…"]);
    d.choose("Import a project…");
    assert!(d.shows("A draft (Word, Markdown, text)"));
    d.choose("A complete copy on Google Drive");
    assert!(d.shows("Link Google Drive first, on the Google Drive page."));
    d.app.overlay = Overlay::None;
    d.menu(&["File", "Open another project…"]);
    d.choose("Import a project…");
    d.choose("A draft (Word, Markdown, text)");
    assert!(d.shows("Drafts · folder"));
    d.choose("Drafts");
    assert!(d.shows("Winter draft.md · draft"));
    assert!(d.shows("Up one folder"));
    d.key(KeyCode::Enter);

    let root = d.app.project.root.clone();
    assert_ne!(root, fs::canonicalize(&first).unwrap(), "{}", d.status());
    assert_eq!(
        root,
        fs::canonicalize(crate::books::documents().join("Winter draft 2")).unwrap()
    );
    assert_eq!(import_snapshot(&dir), before);
    assert_eq!(
        fs::read_to_string(taken.join("shopping.txt")).unwrap(),
        "eggs"
    );
    assert_eq!(d.app.project.meta.title, "Wolf Winter");
    assert!(
        d.status().contains("brought in Wolf Winter"),
        "{}",
        d.status()
    );
    assert!(
        d.status().contains("2 chapters, 3 scenes"),
        "{}",
        d.status()
    );
    let scenes: Vec<String> = d
        .app
        .project
        .nodes
        .iter()
        .filter(|n| n.kind == grimoire_core::project::Kind::Scene && n.in_manuscript)
        .map(|n| n.body.trim().to_string())
        .collect();
    assert_eq!(
        scenes,
        ["The snow came early.", "Nobody left the valley.", "Thaw."]
    );
    let notes = fs::read_dir(root.join("notes"))
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect::<String>();
    assert!(notes.contains("by Sam"), "the title page is kept, in Notes");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_draft_source_lists_only_folders_and_supported_files() {
    if !shelf_home("the_draft_source_lists_only_folders_and_supported_files") {
        return;
    }
    let first = import_fixture("Documents/Open", "Local words.\n");
    let dir = grimoire_core::paths::home().join("Drafts");
    fs::create_dir_all(dir.join("Folder/manuscript")).unwrap();
    fs::create_dir_all(dir.join(".hidden")).unwrap();
    for name in [
        "Word.docx",
        "Markdown.MD",
        "Plain.txt",
        "Other.pdf",
        ".secret.md",
    ] {
        fs::write(dir.join(name), "draft").unwrap();
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.join("Plain.txt"), dir.join("Linked.txt")).unwrap();
        std::os::unix::fs::symlink(dir.join("Folder"), dir.join("Linked folder")).unwrap();
    }
    let mut d = Desk::open(first, 80, 24);
    d.menu(&["File", "Open another project…"]);
    d.choose("Import a project…");
    d.choose("A draft (Word, Markdown, text)");
    d.choose("Drafts");
    for (width, height) in [(80, 24), (170, 48)] {
        d.term = Terminal::new(TestBackend::new(width, height)).unwrap();
        d.draw();
        for name in [
            "Folder · folder",
            "Word.docx · draft",
            "Markdown.MD",
            "Plain.txt",
        ] {
            assert!(d.shows(name), "missing {name}:\n{}", d.rows().join("\n"));
        }
        for name in ["Other.pdf", ".secret", ".hidden", "Linked"] {
            assert!(!d.shows(name), "unexpected {name}");
        }
    }
    d.choose("Folder");
    assert!(
        d.shows("manuscript · folder"),
        "books are browsed for drafts too"
    );
    d.choose("Up one folder");
    assert!(d.shows("Plain.txt"));
    d.key(KeyCode::Esc);
    assert!(d.shows("A draft (Word, Markdown, text)"));
}

#[test]
fn start_a_new_book_also_takes_a_draft() {
    if !shelf_home("start_a_new_book_also_takes_a_draft") {
        return;
    }
    let first = book("draft-new", true);
    let file = first.with_extension("draft.txt");
    fs::write(&file, "CHAPTER ONE\n\nIt began with a letter.\n").unwrap();
    let mut d = Desk::open(first.clone(), 120, 35);
    d.app.run_action(palette::Action::NewBook);
    d.typed(&file.display().to_string());
    assert!(d.shows("bring it in as a new project"));
    d.key(KeyCode::Enter);
    assert!(
        d.status().contains("1 chapter, 1 scene, 5 words"),
        "{}",
        d.status()
    );
    let root = d.app.project.root.clone();
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_file(&file);
}

#[test]
fn progress_shows_the_weeks_and_the_pace_and_a_click_on_the_count_opens_it() {
    let root = book("progress", true);
    let today = chrono::Local::now().date_naive();
    for (back, written) in [(20i64, 900i64), (13, 1200), (6, 600)] {
        grimoire_core::days::record(
            &root,
            grimoire_core::days::Day {
                date: today - chrono::Duration::days(back),
                total: 5000,
                written,
                without_footnotes: None,
            },
        )
        .unwrap();
    }
    let mut d = Desk::open(root.clone(), 120, 40);
    d.menu(&["Tools", "Progress", "Progress…"]);
    assert!(d.shows("PROGRESS"), "{}", d.rows().join("\n"));
    assert!(d.shows("Each week"));
    assert!(d.shows("this week"));
    assert!(
        d.shows("words a week"),
        "a pace from the weeks before this one"
    );
    assert!(!d.shows("streak"));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);

    // Writing is written down, for next time.
    d.key(KeyCode::Tab);
    d.typed("Seven new words for the record today.");
    d.app.note_day(true);
    let record = grimoire_core::days::read(&root);
    let last = record.last().unwrap();
    assert_eq!(last.date, today);
    assert!(last.written >= 7, "{last:?}");

    // The count at the bottom left is a way in.
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    let bottom = d.app.screen.1 - 1;
    d.app.on_click(3, bottom - 1);
    assert_eq!(d.app.overlay, Overlay::None);
    d.app.on_click(3, bottom);
    assert_eq!(d.app.overlay, Overlay::Progress);
}

#[test]
fn a_short_story_starts_with_three_chapters() {
    let first = book("shape-home", true);
    let name = format!("grimoire-ui-shape-{}", std::process::id());
    let story = first.parent().unwrap().join(&name);
    let _ = fs::remove_dir_all(&story);
    let mut d = Desk::open(first.clone(), 120, 35);
    d.app.run_action(palette::Action::NewBook);
    d.draw();
    assert!(d.shows("◂ Novel ▸"));
    d.typed(&name);
    d.key(KeyCode::Tab);
    d.key(KeyCode::Right);
    assert!(d.shows("◂ Short story ▸"), "{}", d.rows().join("\n"));
    assert!(d.shows("A beginning, a middle and an end"));
    d.key(KeyCode::Enter);
    assert!(d.status().contains("(short story)"), "{}", d.status());
    let p = &d.app.project;
    let top: Vec<String> = fs::read_dir(story.join("manuscript"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(top.len(), 3, "three chapters, no parts: {top:?}");
    assert!(top.iter().all(|n| n.contains("Chapter")), "{top:?}");
    let scenes = p
        .nodes
        .iter()
        .filter(|n| n.kind == grimoire_core::project::Kind::Scene && n.in_manuscript)
        .count();
    assert_eq!(scenes, 9);
    assert_eq!(p.meta.target_words, 5_000);
    let _ = fs::remove_dir_all(&story);
}

#[test]
fn a_blank_book_from_the_menu_stays_empty_when_reopened() {
    let first = book("blank-home", true);
    let name = format!("Blank Menu Book {}", std::process::id());
    let blank = first.parent().unwrap().join(&name);
    let _ = fs::remove_dir_all(&blank);
    let mut d = Desk::open(first.clone(), 120, 35);
    d.menu(&["File", "New project…"]);
    d.typed(&name);
    d.key(KeyCode::Tab);
    d.key(KeyCode::Left);
    assert!(d.shows("◂ Blank ▸"));
    assert!(d.shows("An empty manuscript."));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.meta.title, name);
    assert!(d.status().contains("press n to start a scene"));
    assert!(d.app.open.is_none());
    assert_eq!(d.app.project.nodes.len(), 1);
    assert_eq!(fs::read_dir(blank.join("manuscript")).unwrap().count(), 0);
    assert!(!blank.join("novel.toml").exists());
    assert!(!blank.join(".gitignore").exists());
    assert!(d.app.open_book(&first));
    assert!(d.app.open_book(&blank));
    d.draw();
    assert!(d.app.open.is_none());
    assert!(d.shows("Project › New scene…"));
    assert_eq!(d.app.project.nodes.len(), 1);
    assert!(!blank.join("Novel-Format.md").exists());
    fs::remove_dir_all(&blank).unwrap();
}

/// Tick the reading until `done` holds, or give up.
fn until(d: &mut Desk, done: impl Fn(&Desk) -> bool) -> bool {
    for _ in 0..6_000 {
        d.app.tick_reading();
        d.draw();
        if done(d) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    false
}

#[test]
fn read_aloud_highlights_each_sentence_and_the_keys_skip_pause_and_stop() {
    let root = book("read-aloud", true);
    fs::write(
        first_scene(&root),
        "---\ntitle: \"Scene One\"\nstatus: draft\n---\n\nThe rain had stopped. Oren was late.\n\nShe waited.\n",
    )
    .unwrap();
    let mut d = Desk::open(root, 120, 35);
    d.key(KeyCode::Tab);
    d.menu(&["Tools", "Read aloud"]);
    assert_eq!(d.app.overlay, Overlay::Reading);
    assert!(d.shows("reading aloud"), "{}", d.status());
    assert!(d.shows("sentence 1 of 3"), "{}", d.status());
    assert_eq!(
        d.app.editor.selected_text().as_deref(),
        Some("The rain had stopped.")
    );
    d.key(KeyCode::Right);
    assert!(until(&mut d, |d| d.app.editor.selected_text().as_deref()
        == Some("Oren was late.")));
    d.key(KeyCode::Char(' '));
    assert!(d.status().contains("paused"), "{}", d.status());
    d.key(KeyCode::Char(' '));
    d.key(KeyCode::Right);
    assert!(until(&mut d, |d| d.app.editor.selected_text().as_deref()
        == Some("She waited.")));
    // Past the last sentence: the end of the scene.
    d.key(KeyCode::Right);
    assert!(until(&mut d, |d| d.app.reading.is_none()));
    assert!(d.status().contains("end of the scene"), "{}", d.status());
    assert!(!d.app.editor.has_selection());
    assert_eq!(d.app.overlay, Overlay::None);

    // Esc stops it anywhere.
    d.app.run_action(palette::Action::ReadAloud);
    d.draw();
    d.key(KeyCode::Esc);
    assert!(d.app.reading.is_none());
    assert!(d.status().contains("stopped reading"));
}

#[test]
fn r5_read_through_passes_a_scene_with_no_spoken_words() {
    if !shelf_home("r5_read_through_passes_a_scene_with_no_spoken_words") {
        return;
    }
    for chapter in [true, false] {
        let root = book("read-past-silent-scene", true);
        let first = first_scene(&root);
        let silent = first.with_file_name("02-Scene-Two.md");
        let last = first.with_file_name("03-Scene-Three.md");
        fs::write(&first, "A slow ferry.\n").unwrap();
        fs::write(&silent, "[[notes/!!!]]\n").unwrap();
        fs::write(&last, "A bright lantern.\n").unwrap();
        let mut d = Desk::open(root, 120, 35);
        if chapter {
            d.app.start_chapter_reading();
        } else {
            d.app.start_manuscript_reading();
        }
        assert_eq!(d.app.overlay, Overlay::Reading);
        d.key(KeyCode::Char('n'));
        let reading = d
            .app
            .reading
            .as_ref()
            .expect("reading continues after the silent scene");
        assert_eq!(reading.source_path, last);
        assert_eq!(reading.sentences[0].text, "A bright lantern.");
        d.key(KeyCode::Char('p'));
        assert_eq!(d.app.reading.as_ref().unwrap().source_path, first);
    }
}

#[test]
fn the_reading_voice_is_picked_in_settings() {
    let mut d = Desk::open(book("voices", true), 120, 35);
    d.menu(&["Settings", "Writing", "Reading voice…"]);
    assert!(d.shows("READING VOICE"));
    assert!(d.shows("Automatic: the most natural one here"));
    d.key(KeyCode::Down);
    d.key(KeyCode::Enter);
    // Chosen from Settings, the box comes back over the page; the choice is said.
    assert!(
        d.app.msg.contains("Read aloud will use Silent"),
        "{}",
        d.app.msg
    );
}

#[test]
fn goals_start_from_a_month_of_drafting_and_save_to_project_toml() {
    let today = chrono::Local::now().date_naive();
    let root = book("goals", true);
    let mut d = Desk::open(root.clone(), 120, 35);
    d.menu(&["Project", "This project", "Goals…"]);
    assert!(d.shows("GOALS"));
    assert!(d.shows("a month of drafting"));
    assert!(!d.shows("NaNo"));
    // Up from the first row is the last: what to start from.
    d.keys(&[KeyCode::Up, KeyCode::Left]);
    assert!(d.shows("50,000"), "{}", d.rows().join("\n"));
    assert!(d.shows("1,667"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::None);
    assert!(d.app.msg.contains("goals saved"), "{}", d.app.msg);
    let last = today + chrono::Duration::days(29);
    let meta = &d.app.project.meta;
    assert_eq!((meta.target_words, meta.daily_target), (50_000, 1_667));
    assert_eq!(meta.finish_by, Some(last), "thirty days, today the first");
    let toml = fs::read_to_string(root.join("project.toml")).unwrap();
    assert!(toml.contains("target_words = 50000"), "{toml}");
    assert!(toml.contains("daily_target = 1667"), "{toml}");
    assert!(toml.contains(&format!("finish_by = \"{last}\"")), "{toml}");
    assert!(
        toml.contains("part_label"),
        "everything else is kept: {toml}"
    );

    // Typed by hand: the first digit takes the place of what was there, and
    // the commas look after themselves.
    d.app.run_action(palette::Action::Goals);
    d.draw();
    d.typed("52000");
    assert!(d.shows("52,000"), "{}", d.rows().join("\n"));
    d.keys(&[
        KeyCode::Left,
        KeyCode::Left,
        KeyCode::Left,
        KeyCode::Backspace,
    ]);
    d.typed("5");
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.meta.target_words, 55_000);

    // Esc leaves them as they were, empty box or not.
    d.app.run_action(palette::Action::Goals);
    for _ in 0..6 {
        d.key(KeyCode::Backspace);
    }
    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(d.app.project.meta.target_words, 55_000);

    // And no number at all is said, not saved.
    d.app.run_action(palette::Action::Goals);
    d.draw();
    d.typed("0");
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("a goal needs a number above zero"));
    assert_eq!(d.app.project.meta.target_words, 55_000);
}

#[test]
fn r4_box_clearing_the_finish_date_clears_the_month_preset() {
    if !shelf_home("r4_box_clearing_the_finish_date_clears_the_month_preset") {
        return;
    }
    let mut d = Desk::open(book("clear-month", true), 120, 35);
    d.app.run_action(palette::Action::Goals);
    d.keys(&[KeyCode::Up, KeyCode::Left, KeyCode::Enter]);
    d.app.run_action(palette::Action::Goals);
    d.key(KeyCode::Up);
    assert!(d.shows("50,000 words in 30 days"));
    d.key(KeyCode::Down);
    d.key(KeyCode::Down);
    d.key(KeyCode::End);
    while matches!(&d.app.overlay, Overlay::Goals { by, .. } if !by.is_empty()) {
        d.key(KeyCode::Backspace);
    }
    d.keys(&[KeyCode::Up, KeyCode::Up]);
    assert!(!d.shows("50,000 words in 30 days"));
    assert!(d.shows("1,667"));
}

#[test]
fn a_date_to_be_done_by_says_what_that_makes_a_day() {
    let today = chrono::Local::now().date_naive();
    let root = book("goal-date", true);
    let mut d = Desk::open(root.clone(), 120, 35);
    let left = d.app.project.meta.target_words - d.app.daily_progress().total;
    d.app.run_action(palette::Action::Goals);
    d.draw();
    // The mouse picks the row, the keys fill it in.
    d.click_on("no date");
    d.typed("10 day");
    assert!(d.said().contains("isn't a date yet") || d.said().contains("words a day"));
    d.typed("s");
    let a_day = left.div_ceil(11);
    let share = crate::text::thousands(a_day);
    assert!(
        d.said().contains(&format!("that's {share} words a day")),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Enter);
    let meta = &d.app.project.meta;
    let date = today + chrono::Duration::days(10);
    assert_eq!((meta.daily_target, meta.finish_by), (a_day, Some(date)));

    // The page says the same thing, and the box shows the date again.
    d.app.run_action(palette::Action::Progress);
    d.draw();
    assert!(
        d.said()
            .contains(&format!("{share} words a day gets you there by")),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Char('g'));
    assert!(d.shows(&date.format("%B %-d").to_string()));

    // Words that aren't a date stay in the box, and nothing is saved.
    d.click_on("Done by");
    for _ in 0..20 {
        d.key(KeyCode::Backspace);
    }
    d.typed("when it's done");
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::Goals { .. }));
    assert!(d.app.msg.contains("isn't a date yet"), "{}", d.app.msg);
    assert_eq!(d.app.project.meta.finish_by, Some(date));

    // Emptied, the date goes and the numbers stay.
    for _ in 0..20 {
        d.key(KeyCode::Backspace);
    }
    d.key(KeyCode::Enter);
    let meta = &d.app.project.meta;
    assert_eq!((meta.daily_target, meta.finish_by), (a_day, None));
}

#[test]
fn the_goals_to_start_from_are_one_click_away() {
    let mut d = Desk::open(book("goals-mouse", true), 80, 24);
    d.app.run_action(palette::Action::Goals);
    d.draw();
    d.click_on("a short story");
    assert!(d.shows("5,000"), "{}", d.rows().join("\n"));
    d.click_on("keep them");
    assert_eq!(d.app.overlay, Overlay::None);
    let meta = &d.app.project.meta;
    assert_eq!((meta.target_words, meta.daily_target), (5_000, 500));
    // The date takes a click too, and typing goes there.
    let mut d = Desk::open(book("goals-date", true), 120, 35);
    d.app.run_action(palette::Action::Goals);
    d.draw();
    d.click_on("no date");
    d.typed("31 January");
    assert!(d.shows("31 January█"), "{}", d.rows().join("\n"));
}

#[test]
fn progress_fits_a_small_window_and_leaves_out_the_least_first() {
    let root = book("progress-small", true);
    let today = chrono::Local::now().date_naive();
    for back in 1..12 {
        grimoire_core::days::record(
            &root,
            grimoire_core::days::Day {
                date: today - chrono::Duration::days(back * 7),
                total: 5000,
                written: 100 * back,
                without_footnotes: None,
            },
        )
        .unwrap();
    }
    let mut d = Desk::open(root, 80, 24);
    // Nothing written yet: no empty charts, just what there is to say.
    d.app.run_action(palette::Action::Progress);
    d.draw();
    assert!(!d.shows("Each chapter"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Tab);
    d.typed("The first of the words.");

    d.app.run_action(palette::Action::Progress);
    d.draw();
    let (part, small) = (
        format!("{} One", d.app.project.meta.part_label),
        d.rows().join("\n"),
    );
    for said in ["Today", "Lately", "The goal", "Each week", "this week"] {
        assert!(small.contains(said), "{said}: {small}");
    }
    assert!(!small.contains("Each chapter"), "{small}");
    assert!(small.contains("Esc close"), "{small}");
    let oldest = |d: &Desk| {
        let rows = d.rows();
        let at = rows.iter().position(|r| r.contains("Each week")).unwrap();
        let last = rows.iter().position(|r| r.contains("this week ")).unwrap();
        last - at
    };
    d.resize(120, 45);
    assert_eq!(oldest(&d), 8, "{}", d.rows().join("\n"));
    let said = d.said();
    assert!(said.contains("Each chapter"), "{said}");
    assert!(said.contains("the longest: Chapter One, 5 words"), "{said}");
    assert!(said.contains(&part), "{part}: {said}");
    // As the window shrinks, the chapters go before a week does, and the way
    // out never goes.
    for h in (20..45).rev() {
        d.resize(120, h);
        let whole = d.rows().join("\n");
        assert!(whole.contains("Esc close"), "{h}: {whole}");
        assert!(whole.contains("of 80,000 words"), "{h}: {whole}");
        if whole.contains("Each chapter") {
            assert_eq!(oldest(&d), 8, "{h}: {whole}");
        }
    }
    assert!(!d.shows("Each chapter"));
}

#[test]
fn cards_are_added_renamed_moved_and_deleted_from_the_corkboard() {
    let root = book("cork-edit", true);
    let mut d = Desk::open(root, 150, 44);
    d.key(KeyCode::Char('b'));
    assert!(matches!(d.app.overlay, Overlay::Cork { .. }));
    assert!(d.shows("n new scene"), "{}", d.screen());
    let scenes = |d: &Desk| {
        d.app
            .project
            .nodes
            .iter()
            .filter(|n| n.kind == grimoire_core::project::Kind::Scene && n.in_manuscript)
            .count()
    };
    let before = scenes(&d);

    // A new card, named, and the board comes back with it highlighted.
    d.key(KeyCode::Char('n'));
    assert!(matches!(d.app.overlay, Overlay::Create { .. }));
    d.typed("The Lighthouse");
    d.key(KeyCode::Enter);
    assert!(
        matches!(d.app.overlay, Overlay::Cork { .. }),
        "back to the board"
    );
    assert_eq!(scenes(&d), before + 1);
    let card = |d: &Desk| {
        let Overlay::Cork { sel, scope, .. } = &d.app.overlay else {
            panic!("not the board")
        };
        let groups = grimoire_core::cork::board(&d.app.project, d.app.cork_scope(scope));
        let cards: Vec<_> = groups.iter().flat_map(|g| g.cards.clone()).collect();
        d.app.project.nodes[cards[*sel].idx].title.clone()
    };
    assert_eq!(card(&d), "The Lighthouse");

    // Cancelling a prompt on a different card must keep that selection.
    let Overlay::Cork { sel, .. } = &mut d.app.overlay else {
        unreachable!()
    };
    let created = *sel;
    *sel = if created == 0 { 1 } else { 0 };
    let selected = card(&d);
    assert_ne!(selected, "The Lighthouse");
    d.key(KeyCode::Char('r'));
    d.key(KeyCode::Esc);
    assert_eq!(card(&d), selected);
    let Overlay::Cork { sel, .. } = &mut d.app.overlay else {
        unreachable!()
    };
    *sel = created;

    // Moved one place earlier, still highlighted.
    d.key(KeyCode::Char('<'));
    assert!(matches!(d.app.overlay, Overlay::Cork { .. }));
    assert_eq!(card(&d), "The Lighthouse");

    // Renamed.
    d.key(KeyCode::Char('r'));
    assert!(matches!(d.app.overlay, Overlay::Rename { .. }));
    d.typed("The Pier");
    d.key(KeyCode::Enter);
    assert_eq!(card(&d), "The Pier");

    // To the Trash, asking first; a no leaves it.
    d.key(KeyCode::Char('d'));
    assert!(matches!(d.app.overlay, Overlay::Confirm { .. }));
    d.key(KeyCode::Char('n'));
    assert!(matches!(d.app.overlay, Overlay::Cork { .. }));
    assert_eq!(scenes(&d), before + 1);
    d.key(KeyCode::Char('d'));
    d.key(KeyCode::Char('y'));
    assert!(matches!(d.app.overlay, Overlay::Cork { .. }));
    assert_eq!(scenes(&d), before);
}

#[test]
fn ctrl_v_pastes_what_was_copied_and_ctrl_a_selects_the_scene() {
    let mut d = Desk::open(book("paste", true), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("The lamp was lit.");
    d.ctrl('a');
    assert!(
        d.app
            .editor
            .selected_text()
            .is_some_and(|t| t.contains("The lamp was lit."))
    );
    d.app.editor.select((0, 4), (0, 8));
    d.ctrl('c');
    d.app.editor.clear_selection();
    d.key(KeyCode::End);
    d.ctrl('v');
    assert!(
        d.app.editor.lines[0].ends_with("lit.lamp"),
        "{:?}",
        d.app.editor.lines[0]
    );
    // Into a box being typed in, too.
    d.key(KeyCode::Esc);
    d.app.run_action(palette::Action::NewBook);
    d.ctrl('v');
    assert!(matches!(&d.app.overlay, Overlay::NewBook { buf, .. } if buf == "lamp"));
}

#[test]
fn ctrl_b_and_ctrl_i_mark_the_word_at_the_cursor() {
    let mut d = Desk::open(book("emph", true), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("very late");
    d.app.editor.place(0, 2);
    d.ctrl('i');
    assert!(
        d.app.editor.lines[0].starts_with("*very* late"),
        "{:?}",
        d.app.editor.lines[0]
    );
    d.ctrl('i');
    assert!(
        d.app.editor.lines[0].starts_with("very late"),
        "again takes it off"
    );
    d.app.editor.place(0, 7);
    d.ctrl('b');
    assert!(
        d.app.editor.lines[0].starts_with("very **late**"),
        "{:?}",
        d.app.editor.lines[0]
    );
    // Both are on the Edit menu, for terminals where Ctrl-I is Tab.
    let tools: Vec<String> = d
        .app
        .bar_rows(crate::palette::Title::Edit)
        .into_iter()
        .map(|r| r.label)
        .collect();
    assert!(
        tools.iter().any(|l| l.starts_with("Italic"))
            && tools.iter().any(|l| l.starts_with("Bold"))
    );
}

#[test]
fn u_in_the_trash_puts_a_deleted_scene_back_where_it_was() {
    let root = book("restore", true);
    let scene = first_scene(&root);
    recovery::keep(&root, &scene, "Words to decide about later.").unwrap();
    let mut d = Desk::open(root.clone(), 150, 40);
    d.key(KeyCode::Esc);
    // Delete Scene One (the tree starts on it after Project Format).
    for _ in 0..30 {
        if d.app
            .visible
            .get(d.app.sel)
            .is_some_and(|&i| d.app.project.nodes[i].path == scene)
        {
            break;
        }
        d.key(KeyCode::Down);
    }
    d.key(KeyCode::Char('d'));
    d.key(KeyCode::Char('y'));
    assert!(!scene.exists());
    // Highlight it in the Trash.
    let trashed = d
        .app
        .project
        .nodes
        .iter()
        .position(|n| n.path.to_string_lossy().ends_with("-01-Scene-One.md"))
        .expect("in the Trash");
    d.app.reveal(trashed);
    d.draw();
    assert!(d.app.selection_in_trash(), "found it in the Trash");
    d.key(KeyCode::Char('u'));
    assert!(scene.exists(), "back where it was: {}", d.status());
    assert!(d.status().contains("restored"), "{}", d.status());
    // The words left for later went with it and came back with it.
    let waiting = recovery::pending(&Project::load(&root).unwrap());
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].scene, scene);
    assert_eq!(waiting[0].text, "Words to decide about later.");
}

#[test]
fn the_keyboard_selects_and_moves_a_word_at_a_time() {
    let mut d = Desk::open(book("words", true), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("She didn't look back.");
    let mods = |d: &mut Desk, code: KeyCode, m: KeyModifiers| d.press(KeyEvent::new(code, m));
    // Ctrl-← twice from the end: the start of "look".
    mods(&mut d, KeyCode::Left, KeyModifiers::CONTROL);
    mods(&mut d, KeyCode::Left, KeyModifiers::CONTROL);
    assert_eq!(d.app.editor.cx, 11);
    // Shift-Ctrl-→ selects the word.
    mods(
        &mut d,
        KeyCode::Right,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_eq!(d.app.editor.selected_text().as_deref(), Some("look"));
    // Shift-← trims it by a letter.
    mods(&mut d, KeyCode::Left, KeyModifiers::SHIFT);
    assert_eq!(d.app.editor.selected_text().as_deref(), Some("loo"));
    // Ctrl-Backspace at the end takes the last word.
    mods(&mut d, KeyCode::End, KeyModifiers::CONTROL);
    mods(&mut d, KeyCode::Backspace, KeyModifiers::CONTROL);
    assert!(
        d.app.editor.lines[0].starts_with("She didn't look "),
        "{:?}",
        d.app.editor.lines[0]
    );
    // A Mac's Option-← is Alt-b: a word back, never a typed "b".
    let before = d.app.editor.lines[0].clone();
    mods(&mut d, KeyCode::Char('b'), KeyModifiers::ALT);
    mods(&mut d, KeyCode::Char('x'), KeyModifiers::ALT);
    assert_eq!(d.app.editor.lines[0], before, "nothing typed");
    // AltGr (Ctrl+Alt on Windows) types a literal @ inside a word.
    mods(&mut d, KeyCode::End, KeyModifiers::CONTROL);
    d.typed("name");
    mods(
        &mut d,
        KeyCode::Char('@'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    assert!(
        d.app.editor.lines[0].ends_with("name@"),
        "{:?}",
        d.app.editor.lines[0]
    );
}

#[test]
fn a_double_click_picks_a_word_and_boxes_on_top_keep_their_clicks() {
    let mut d = Desk::open(book("clicks", true), 120, 35);
    d.key(KeyCode::Tab);
    d.typed("The lighthouse keeper slept.");
    d.draw();
    let (x, y) = d
        .rows()
        .iter()
        .enumerate()
        .find_map(|(y, row)| {
            row.find("lighthouse")
                .map(|b| (row[..b].chars().count() as u16 + 2, y as u16))
        })
        .expect("on screen");
    d.app.on_click(x, y);
    d.app.on_click(x, y);
    d.draw();
    assert_eq!(d.app.editor.selected_text().as_deref(), Some("lighthouse"));
    d.app.on_click(x, y);
    assert!(
        d.app
            .editor
            .selected_text()
            .is_some_and(|t| t.starts_with("The lighthouse"))
    );

    // With a menu up, the wheel moves it, and a click on the outline behind
    // it only closes the menu.
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    d.key(KeyCode::Down);
    let sel = d.app.sel;
    let t = d.app.rect_tree;
    d.app.on_scroll(t.x + 2, t.y + 3, true);
    assert!(matches!(d.app.overlay, Overlay::Bar { sel: 1, .. }));
    d.app.on_click(t.x + 2, t.y + 3);
    assert!(!d.menu_open());
    assert_eq!(d.app.sel, sel);
}

#[test]
fn details_set_status_pov_target_and_leave_a_scene_out_of_exports() {
    let root = book("details", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root, 120, 40);
    d.key(KeyCode::Tab);
    d.menu(&["Project", "Scene details…"]);
    assert!(d.shows("DETAILS · SCENE ONE"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Right); // status: outline -> draft
    d.key(KeyCode::Down);
    d.typed("Wren");
    d.keys(&[KeyCode::Down, KeyCode::Down]);
    for _ in 0..4 {
        d.key(KeyCode::Backspace);
    }
    d.typed("2500");
    d.key(KeyCode::Down);
    d.key(KeyCode::Char(' ')); // in exports: no
    d.key(KeyCode::Enter);
    assert!(d.status().contains("details saved"), "{}", d.status());
    d.app.commit_saves();
    let text = fs::read_to_string(&scene).unwrap();
    for want in [
        "status: draft",
        "pov: Wren",
        "target: 2500",
        "compile: false",
    ] {
        assert!(text.contains(want), "{want} in {text}");
    }
    // Esc leaves it as it was.
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    d.app.run_action(palette::Action::Details);
    d.key(KeyCode::Right);
    d.key(KeyCode::Esc);
    d.app.commit_saves();
    assert!(
        fs::read_to_string(&scene)
            .unwrap()
            .contains("status: draft")
    );
}

#[test]
fn the_details_of_a_scene_are_filled_in_with_the_mouse() {
    let root = book("details-mouse", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root, 100, 30);
    d.app.run_action(palette::Action::Details);
    d.draw();
    // A word that's in view is chosen by clicking it, both ways.
    d.click_on("done");
    d.click_on("revised");
    // A click anywhere on another row picks it, and typing goes there.
    d.click_on("Point of view");
    d.typed("Wren");
    d.click_on("left out");
    d.click_on("Enter save");
    assert!(d.app.msg.contains("details saved"), "{}", d.app.msg);
    d.app.commit_saves();
    let text = fs::read_to_string(&scene).unwrap();
    for want in ["status: revised", "pov: Wren", "compile: false"] {
        assert!(text.contains(want), "{want} in {text}");
    }
}

#[test]
fn spelling_can_be_british_canadian_or_australian() {
    let mut d = Desk::open(book("lang", true), 120, 40);
    d.app.load_speller_now();
    assert!(!d.app.speller.as_ref().unwrap().is_correct("colour"));
    d.menu(&[
        "Settings",
        "Writing",
        "Editor",
        "Spelling: American English",
    ]);
    // A setting stays open to show its new state.
    assert_eq!(
        d.app.overlay,
        Overlay::Deck(crate::app::wros::Page::Settings)
    );
    assert!(
        d.shows("Spelling: British English"),
        "{}",
        d.rows().join("\n")
    );
    assert!(d.app.speller.as_ref().unwrap().is_correct("colour"));
    assert!(d.app.speller.as_ref().unwrap().is_correct("realise"));
}

// ---- WritingDeck appliance foundation --------------------------------------

#[test]
fn f12_and_esc_never_open_a_dashboard() {
    use crate::app::wros::Page;
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 50), (170, 48)] {
        let mut d = Desk::open(book(&format!("desk-without-dashboard-{w}"), true), w, h);
        let text = d.app.editor.text();
        let focus = d.app.focus;
        d.key(KeyCode::F(12));
        assert_eq!(d.app.overlay, Overlay::None);
        d.key(KeyCode::Esc);
        assert!(d.menu_open());
        d.key(KeyCode::F(12));
        assert!(d.menu_open());
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);

        d.menu(&["View", "Workspaces"]);
        assert!(matches!(
            d.app.overlay,
            Overlay::Deck(Page::Workspaces { .. })
        ));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);

        d.menu(&["Help", "Interactive tutorial"]);
        d.key(KeyCode::Enter);
        assert_eq!(d.app.overlay, Overlay::Deck(Page::Lesson { id: 1 }));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::Deck(Page::Tutorial { sel: 0 }));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);

        d.menu(&[
            "Settings",
            "Look and keyboard",
            "Keyboard",
            "Keyboard shortcuts",
        ]);
        assert!(matches!(
            d.app.overlay,
            Overlay::Deck(Page::Shortcuts { .. })
        ));
        d.key(KeyCode::Esc);
        assert_eq!(
            d.app.deck.shell.nav.current(),
            crate::app::shell::Route::KeyboardPage
        );
        for _ in 0..3 {
            assert_eq!(d.app.overlay, Overlay::Deck(Page::Settings));
            d.key(KeyCode::Esc);
        }
        assert_eq!(d.app.overlay, Overlay::None);

        d.app.open_system_settings();
        d.key(KeyCode::End);
        assert!(d.shows("▸ Keyboard shortcuts"));
        assert!(!d.shows("Show dashboard on startup"));
        d.key(KeyCode::Enter);
        assert!(matches!(
            d.app.overlay,
            Overlay::Deck(Page::Shortcuts { .. })
        ));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::Deck(Page::System { sel: 11 }));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);
        assert_eq!(d.app.editor.text(), text);
        assert_eq!(d.app.focus, focus);
    }
}

#[test]
fn wros_outline_toggles_without_focus_mode_and_persists() {
    let root = book("deck-outline", true);
    let mut d = Desk::open(root.clone(), 100, 30);
    // F10 opens the menu (rc13); the outline has no default key.
    d.key(KeyCode::F(10));
    assert!(d.menu_open());
    d.key(KeyCode::Esc);
    let toggle = |d: &mut Desk| {
        d.ctrl('k');
        d.typed("toggle outline");
        d.key(KeyCode::Enter);
    };
    toggle(&mut d);
    assert!(!d.app.deck.state.current().outline);
    assert!(!d.app.focus_mode);
    assert_eq!(d.app.rect_tree.width, 0);
    assert_eq!(d.app.focus, Focus::Editor);
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Editor);
    let store = grimoire_core::workspaces::Store::load(&root).unwrap();
    assert!(!store.state.current().outline);
    toggle(&mut d);
    assert!(d.app.rect_tree.width > 0);
}

#[test]
fn wros_strict_focus_hides_reference_panes_without_closing_them() {
    let mut d = with_wren("deck-focus-codex");
    assert!(d.app.codex.is_some());
    d.ctrl('d');
    assert!(d.app.focus_mode);
    assert_eq!(d.app.rect_codex.width, 0);
    assert_eq!(d.app.rect_beside.width, 0);
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Editor);
    d.key(KeyCode::Esc);
    assert!(d.menu_open(), "an invisible reference must not eat Escape");
    d.key(KeyCode::Esc);
    d.ctrl('d');
    assert!(
        d.app.codex.is_some(),
        "same note comes back without duplicating it"
    );
    assert!(d.app.rect_codex.width > 0);
}

#[test]
fn a_saved_dashboard_layout_still_loads_and_is_kept() {
    use grimoire_core::workspaces::{Store, Widget};
    let root = book("saved-dashboard-layout", true);
    let mut old = Store::load(&root).unwrap();
    old.state.launch_dashboard = true;
    old.state.dashboard.retain(|w| w.widget != Widget::Pins);
    old.state.dashboard.swap(0, 1);
    old.state.dashboard[0].visible = false;
    old.save().unwrap();
    let path = Store::path(&root);
    let original = fs::read(&path).unwrap();

    let mut d = Desk::open(root, 80, 24);
    d.app.init_wros(true);
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(d.app.deck.state.dashboard, old.state.dashboard);
    assert!(d.app.deck.state.launch_dashboard);
    assert_eq!(fs::read(path).unwrap(), original);

    d.app.toggle_outline();
    let saved = Store::load(&d.root).unwrap();
    assert_ne!(saved.state.current().outline, old.state.current().outline);
    assert_eq!(saved.state.dashboard, old.state.dashboard);
    assert!(saved.state.launch_dashboard);
}

#[test]
fn wros_workspaces_restore_document_cursor_and_width() {
    use crate::app::wros::Page;
    let mut d = Desk::open(book("deck-workspace", true), 120, 40);
    d.key(KeyCode::Tab);
    d.typed("Original words. ");
    let old_pos = (d.app.editor.cy, d.app.editor.cx);
    d.app.overlay = Overlay::Deck(Page::Workspaces { sel: 1 });
    d.key(KeyCode::Char('+'));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.deck.state.selected, 1);
    assert_eq!(d.app.rect_tree.width + 2, 32);
    d.app.editor.place(0, 0);
    d.app.overlay = Overlay::Deck(Page::Workspaces { sel: 0 });
    d.key(KeyCode::Enter);
    assert_eq!((d.app.editor.cy, d.app.editor.cx), old_pos);
    assert_eq!(d.app.rect_tree.width + 2, 30);
    assert!(d.app.editor.text().contains("Original words."));
}

#[test]
fn desk_round4_equalise_keeps_the_hidden_layout_hidden() {
    use crate::app::{
        outline::DeskView,
        pair::{Command, Mode},
    };
    let mut desk = Desk::open(book("hidden-desk-equalise", true), 100, 30);
    let fixture = tempfile::tempdir().unwrap();
    desk.app
        .commonplace
        .set_paths(fixture.path().join("library"), fixture.path().join("cache"));
    desk.app.pair.available = true;
    desk.app
        .pair
        .command(Command::OpenBeside(DeskView::Read), DeskView::Write);
    desk.app.pair.drag(600);
    desk.app.switch_desk_view(DeskView::Study);
    desk.press(KeyEvent::new(
        KeyCode::Char('e'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(desk.app.pair.mode, Mode::Solo);
    assert_eq!(desk.app.desk_view, DeskView::Study);
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().pair_ratio(),
        Some(600)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round4_narrow_notice_explains_how_to_get_help() {
    let mut desk = Desk::open(book("narrow-help", true), 30, 10);
    desk.term
        .draw(|f| ui::draw_desk_tile(f, &mut desk.app, None, None, true, false))
        .unwrap();
    assert!(desk.shows("Ctrl-D then F1"));
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round4_narrow_find_keeps_its_insertion_point() {
    let mut desk = Desk::open(book("narrow-find-caret", true), 100, 30);
    desk.app.pair.available = true;
    desk.app.pair.command(
        app::pair::Command::OpenBeside(app::outline::DeskView::Read),
        desk.app.desk_view,
    );
    desk.ctrl('f');
    desk.typed("tde");
    desk.key(KeyCode::Left);
    desk.key(KeyCode::Left);
    assert_eq!(desk.app.caret, Some(1));
    let mut narrow = Terminal::new(TestBackend::new(30, 10)).unwrap();
    narrow
        .draw(|f| ui::draw_desk_tile(f, &mut desk.app, None, None, true, false))
        .unwrap();
    on_key(
        &mut desk.app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        &mut desk.armed,
    );
    assert_eq!(desk.app.pair.mode, app::pair::Mode::Focus);
    desk.term
        .draw(|f| ui::draw_desk_tile(f, &mut desk.app, None, None, false, true))
        .unwrap();
    desk.key(KeyCode::Char('i'));
    assert!(matches!(&desk.app.overlay, Overlay::Find { query, .. } if query == "tide"));
}

#[test]
fn desk_review_writer_shortcut_takes_precedence_over_equalise() {
    use wros_sys::shortcuts::Action;

    let mut d = Desk::open(book("desk-equalise-alias", true), 100, 30);
    d.app.pair.available = true;
    d.app.pair.command(
        app::pair::Command::OpenBeside(app::outline::DeskView::Read),
        d.app.desk_view,
    );
    d.app.pair.drag(600);
    d.app
        .deck
        .shortcuts
        .bindings
        .push(wros_sys::shortcuts::Binding {
            chord: "Ctrl+Alt+E".into(),
            action: Action::Save,
        });
    let equalise = KeyEvent::new(
        KeyCode::Char('e'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    );
    d.press(equalise);
    assert_eq!(d.app.pair.saved.as_ref().unwrap().pair_ratio(), Some(600));
    assert!(d.app.msg.contains("saved"), "{}", d.app.msg);
    d.app.deck.shortcuts.bindings.clear();
    d.press(equalise);
    assert_eq!(d.app.pair.saved.as_ref().unwrap().pair_ratio(), Some(500));

    d.app
        .deck
        .shortcuts
        .bindings
        .push(wros_sys::shortcuts::Binding {
            chord: "Ctrl+Alt+S".into(),
            action: Action::Save,
        });
    let layout = d.app.pair.saved.clone();
    d.press(KeyEvent::new(
        KeyCode::Char('s'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(d.app.pair.saved, layout);
}

#[test]
fn desk_review_refused_split_does_not_prepare_outline() {
    use crate::app::outline::DeskView;
    use crate::app::pair::Command;

    let fixture = tempfile::tempdir().unwrap();
    let library = fixture.path().join("Commonplace");
    let mut d = Desk::open(book("desk-outline-preflight", true), 100, 30);
    d.app
        .commonplace
        .set_paths(library.clone(), fixture.path().join("cache"));
    d.app.pair.available = true;
    d.app
        .pair
        .command(Command::OpenBeside(DeskView::Read), DeskView::Write);
    d.app
        .pair
        .command(Command::OpenBelow(DeskView::Study), DeskView::Read);
    d.app.activate_paired_view(DeskView::Read);
    let before = d.app.pair.saved.clone();
    d.app.pair_command(Command::OpenBeside(DeskView::Outline));
    assert!(d.app.msg.contains("nested at most one level"));
    assert!(d.app.project.meta.outline_tag.is_none());
    assert!(!library.exists());
    assert_eq!(d.app.pair.saved, before);
}

#[cfg(target_os = "linux")]
#[test]
fn desk_review_narrow_confirmation_exposes_escape_and_widen() {
    let mut d = Desk::open(book("desk-narrow-confirm", true), 30, 10);
    d.app.pair.available = true;
    d.app.pair.command(
        app::pair::Command::OpenBeside(app::outline::DeskView::Read),
        d.app.desk_view,
    );
    d.app.overlay = Overlay::Confirm {
        path: first_scene(&d.root),
        name: "Draft".into(),
        noun: "scene".into(),
        words: 0,
        permanent: false,
        trash_entries: None,
    };
    d.term
        .draw(|f| ui::draw_desk_tile(f, &mut d.app, None, None, true, false))
        .unwrap();
    assert!(d.shows("Esc"));
    assert!(d.shows("Ctrl-D"));
    on_key(
        &mut d.app,
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
        &mut d.armed,
    );
    assert_eq!(d.app.pair.mode, app::pair::Mode::Focus);
    assert!(matches!(d.app.overlay, Overlay::Confirm { .. }));
    on_key(
        &mut d.app,
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        &mut d.armed,
    );
    assert_eq!(d.app.overlay, Overlay::None);
}

#[test]
fn wros_custom_shortcuts_are_additive_and_logical() {
    use crate::app::wros::Page;
    for layout in ["qwerty", "colemak", "colemak-dh"] {
        let mut d = Desk::open(book(&format!("deck-shortcuts-{layout}"), true), 100, 30);
        d.app.overlay = Overlay::Deck(Page::Shortcuts {
            sel: 1,
            capture: true,
        });
        d.press(KeyEvent::new(
            KeyCode::Char('g'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        ));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);
        d.press(KeyEvent::new(
            KeyCode::Char('g'),
            KeyModifiers::CONTROL | KeyModifiers::ALT,
        ));
        assert_eq!(d.app.overlay, Overlay::Deck(Page::Tutorial { sel: 0 }));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None, "Esc goes back to writing");
        d.app.focus = Focus::Editor;
        d.ctrl('s');
        assert!(
            d.app.msg.contains("saved"),
            "legacy Ctrl-S still works under {layout}"
        );
        d.typed("é € λ ");
        assert!(
            d.app.editor.text().contains("é € λ"),
            "OS-translated Unicode stays unchanged"
        );
    }
}

#[test]
fn an_old_shortcuts_file_with_dashboard_still_loads() {
    use crate::app::wros::Page;
    let root = book("old-dashboard-shortcuts", true);
    let path = root.join(".grimoire/writingdeck/shortcuts.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let old = r#"{"version":1,"bindings":[
        {"chord":"F12","action":"dashboard"},
        {"chord":"Ctrl+Alt+G","action":"dashboard"},
        {"chord":"F11","action":"tutorial"}
    ]}"#;
    fs::write(&path, old).unwrap();
    let mut d = Desk::open(root, 100, 30);
    d.key(KeyCode::F(12));
    d.press(KeyEvent::new(
        KeyCode::Char('g'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(d.app.overlay, Overlay::None);
    d.key(KeyCode::F(11));
    assert_eq!(d.app.overlay, Overlay::Deck(Page::Tutorial { sel: 0 }));
    d.key(KeyCode::Esc);
    assert_eq!(fs::read_to_string(&path).unwrap(), old);

    d.menu(&[
        "Settings",
        "Look and keyboard",
        "Keyboard",
        "Keyboard shortcuts",
        "Interactive tutorial",
    ]);
    d.key(KeyCode::F(12));
    assert!(!fs::read_to_string(&path).unwrap().contains("dashboard"));
    let mut reopened = Desk::open(d.root.clone(), 100, 30);
    reopened.key(KeyCode::F(12));
    assert_eq!(
        reopened.app.overlay,
        Overlay::Deck(Page::Tutorial { sel: 0 })
    );
}

#[test]
fn wros_recovery_prompt_still_takes_precedence_at_startup() {
    let root = book("deck-startup-recovery", true);
    recovery::keep(&root, &first_scene(&root), "Recovered WritingDeck words.").unwrap();
    let mut d = Desk::open(root, 80, 24);
    d.app.deck.state.launch_dashboard = true;
    d.app.init_wros(true);
    assert!(matches!(d.app.overlay, Overlay::Recover { .. }));
}

#[test]
fn wros_keyboard_preview_field_is_not_manuscript_text() {
    use crate::app::wros::Page;
    let mut d = Desk::open(book("deck-keyboard-field", true), 80, 24);
    let text = d.app.editor.text();
    d.app.overlay = Overlay::Deck(Page::KeyboardTest {
        text: String::new(),
    });
    d.typed("qwerty arstneio ? €");
    let Overlay::Deck(Page::KeyboardTest { text: field }) = &d.app.overlay else {
        panic!("question marks must stay in the preview field");
    };
    assert_eq!(field, "qwerty arstneio ? €");
    assert_eq!(d.app.editor.text(), text);
    d.key(KeyCode::Esc);
    assert_eq!(d.app.editor.text(), text);
}

#[test]
fn inserting_footnote_creates_one_undoable_edit_without_rewriting_existing_notes() {
    let root = book("footnote-create", true);
    let mut d = Desk::open(root, 120, 40);
    d.app.focus = Focus::Editor;
    d.app.editor.scene_end();
    let original = d.app.editor.text();
    let current = d.app.open.unwrap();
    d.app.run_action(palette::Action::InsertFootnote);
    let inserted = d.app.editor.text();
    assert_ne!(inserted, original);
    assert_eq!(d.app.project.nodes[current].body, inserted);
    assert!(inserted.contains("[^fn-1]"));
    assert!(inserted.ends_with("[^fn-1]: "));
    assert_eq!(
        d.app.editor.lines[d.app.editor.cy]
            .chars()
            .take(d.app.editor.cx)
            .collect::<String>(),
        "[^fn-1]: "
    );
    assert!(d.app.project.nodes[current].dirty);
    assert!(d.app.editor.undo(), "single undo reverts generated markup");
    d.app.flush();
    assert_eq!(d.app.editor.text(), original);
    assert_eq!(d.app.project.nodes[current].body, original);

    // A real selection needs an actual source character; selecting a
    // position in an empty scene clamps to an empty range.
    d.app.editor.insert_str("A");
    d.app.flush();
    let selected_source = d.app.editor.text();
    d.app.editor.select((0, 0), (0, 1));
    assert!(d.app.editor.has_selection());
    d.app.run_action(palette::Action::InsertFootnote);
    assert_eq!(d.app.editor.text(), selected_source);
    assert!(d.app.editor.has_selection());
    d.app.editor.clear_selection();

    // Read-only source files are not candidates for insertion.
    d.app.project.nodes[current].read_only = true;
    d.app.run_action(palette::Action::InsertFootnote);
    assert_eq!(d.app.editor.text(), selected_source);
}

#[test]
fn wros_export_tutorial_requires_a_real_demo_markdown_artifact() {
    let root = std::env::temp_dir().join(format!("wd-export-lesson-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    grimoire_core::tutorial::create_demo(&root).unwrap();
    let mut d = Desk::open(root.clone(), 120, 40);
    d.app.deck.progress.start(35).unwrap();
    d.app.open_export();
    if let Overlay::Export { formats, .. } = &mut d.app.overlay {
        *formats = [false; 5];
    } else {
        panic!("export dialog expected");
    }
    d.key(KeyCode::Char('x'));
    assert!(!d.app.deck.progress.completed.contains(&35));
    assert!(
        !root.join("exports").exists(),
        "invalid selection must not write files"
    );

    if let Overlay::Export { formats, .. } = &mut d.app.overlay {
        formats[4] = true; // Only the source-preserving Markdown edition.
    }
    d.key(KeyCode::Char('x'));
    if matches!(
        d.app.overlay,
        Overlay::Export {
            tks: Some(_),
            done: None,
            ..
        }
    ) {
        d.key(KeyCode::Char('x')); // Real TK warning requires deliberate retry.
    }
    assert!(d.app.deck.progress.completed.contains(&35), "{}", d.app.msg);
    assert!(
        fs::read_dir(root.join("exports"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .any(|e| {
                e.path().extension().is_some_and(|ext| ext == "md")
                    && e.metadata().is_ok_and(|m| m.is_file() && m.len() > 0)
            }),
        "completion requires an actual nonempty Markdown output"
    );
    let persisted = grimoire_core::tutorial::Store::load(&root).unwrap();
    assert!(persisted.progress.completed.contains(&35));

    let mut novel = export_desk("export-lesson-real-book", "Original words.");
    novel.app.deck.progress.start(35).unwrap();
    if let Overlay::Export { formats, .. } = &mut novel.app.overlay {
        *formats = [false, false, false, false, true];
    }
    novel.key(KeyCode::Char('x'));
    assert!(
        novel.root.join("exports").exists(),
        "ordinary export still works"
    );
    assert!(
        !novel.app.deck.progress.completed.contains(&35),
        "an ordinary novel is not a safe tutorial demo"
    );
}

#[test]
fn wros_tutorial_uses_actual_editor_and_persists_verified_progress() {
    let root =
        std::env::temp_dir().join(format!("grimoire-deck-tutorial-ui-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    grimoire_core::tutorial::create_demo(&root).unwrap();
    let mut d = Desk::open(root, 80, 24);
    d.app.deck.progress.start(4).unwrap();
    d.app.focus = Focus::Editor;
    d.typed("My own new sentence. ");
    assert!(d.app.deck.progress.completed.contains(&4));
    let saved = grimoire_core::tutorial::Store::load(&d.root).unwrap();
    assert!(saved.progress.completed.contains(&4));
    d.app.deck.progress.start(4).unwrap();
    assert_eq!(d.app.deck.progress.active, Some(4));
    assert!(
        d.app.deck.progress.start(51).is_err(),
        "a lesson this catalog lacks cannot start"
    );
    assert!(d.app.deck.progress.start(31).is_ok());
    d.app.deck.progress.start(25).unwrap();
    assert_eq!(d.app.deck.progress.active, Some(25));
    assert!(!d.app.deck.progress.completed.contains(&25));
}

#[test]
fn wros_every_lesson_links_to_real_searchable_offline_help() {
    for l in grimoire_core::tutorial::lessons() {
        assert!(
            crate::help::TOPICS.iter().any(|t| t.id == l.help_topic),
            "lesson {} has no help",
            l.id
        );
    }
}

#[test]
fn wros_every_catalog_lesson_launches_from_the_tutorial_menu_in_a_safe_demo() {
    use crate::app::wros::Page;
    for (width, height) in [(80, 24), (136, 42)] {
        for lesson in grimoire_core::tutorial::lessons() {
            let root = std::env::temp_dir().join(format!(
                "grimoire-tutorial-launch-{}-{width}-{}",
                lesson.id,
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&root);
            grimoire_core::tutorial::create_demo(&root).unwrap();
            let mut desk = Desk::open(root, width, height);
            desk.app.deck.simulate();
            desk.app.overlay = Overlay::Deck(Page::Tutorial {
                sel: lesson.id as usize - 1,
            });
            desk.key(KeyCode::Enter);
            assert_eq!(
                desk.app.overlay,
                Overlay::Deck(Page::Lesson { id: lesson.id })
            );
            desk.key(KeyCode::Enter);
            assert_ne!(
                desk.app.overlay,
                Overlay::Deck(Page::Lesson { id: lesson.id }),
                "lesson {} stayed on its instructions at {width}×{height}: {}",
                lesson.id,
                desk.app.deck.note
            );
        }
    }
}

#[test]
fn wros_async_system_status_is_explicitly_simulated_and_does_not_block_writing() {
    use crate::app::wros::Page;
    let mut d = Desk::open(book("deck-system-worker", true), 100, 30);
    d.app.deck.simulate();
    d.app.open_system_settings();
    d.key(KeyCode::Esc);
    d.app.focus = Focus::Editor;
    d.typed("Writing while status loads. ");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while d.app.deck.busy && std::time::Instant::now() < deadline {
        d.app.tick_deck();
        std::thread::yield_now();
    }
    assert!(d.app.deck.snapshot.as_ref().unwrap().simulated);
    assert!(d.app.editor.text().contains("Writing while status loads."));
    d.app.overlay = Overlay::Deck(Page::System { sel: 9 });
    d.key(KeyCode::Enter);
    assert!(matches!(
        d.app.overlay,
        Overlay::Deck(Page::Power { yes: false, .. })
    ));
    assert!(
        !d.app.deck.busy,
        "merely opening confirmation never powers off"
    );
    d.key(KeyCode::Enter); // default cancel
    assert!(!d.app.deck.busy);
}

#[test]
fn wros_bad_layout_state_is_preserved_while_manuscript_still_saves() {
    let root = book("deck-layout-corrupt", true);
    let path = grimoire_core::workspaces::Store::path(&root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "broken layout").unwrap();
    let mut d = Desk::open(root, 80, 24);
    d.key(KeyCode::Tab);
    d.typed("Words must still save. ");
    d.key(KeyCode::F(10));
    d.ctrl('s');
    assert_eq!(fs::read_to_string(path).unwrap(), "broken layout");
    assert!(
        fs::read_to_string(first_scene(&d.root))
            .unwrap()
            .contains("Words must still save.")
    );
}

// ---- Independent editable documents (WritingDeck M3b) -------------------

fn secondary_book(tag: &str, width: u16, height: u16, many_lines: bool) -> (Desk, PathBuf) {
    let root = book(tag, true);
    let primary = first_scene(&root);
    let body = if many_lines {
        (0..100)
            .map(|i| format!("Primary paragraph {i}.\n"))
            .collect::<String>()
    } else {
        "Primary alpha remains here.\n".into()
    };
    fs::write(
        &primary,
        format!("---\ntitle: Scene One\nkeep: 'raw: value' # unchanged\n---\n\n{body}"),
    )
    .unwrap();
    let note = root.join("research/side-research.md");
    let body = if many_lines {
        (0..100)
            .map(|i| format!("Secondary paragraph {i}.\n"))
            .collect::<String>()
    } else {
        "Secondary beta lives here.\n".into()
    };
    fs::write(&note, format!("---\ntitle: Side Research\ncustom:\n  list: [one, two] # retained\nunknown: 'a: b'\n---\n\n{body}")).unwrap();
    (Desk::open(root, width, height), note)
}

fn choose_secondary(d: &mut Desk, note: &Path) {
    d.app
        .run_action(palette::Action::EditSecondary(note.to_path_buf()));
    d.draw();
    assert_eq!(d.app.focus, Focus::Secondary, "{}", d.rows().join("\n"));
}

#[test]
fn wros_secondary_works_at_all_four_sizes_and_saves_raw_frontmatter() {
    use grimoire_core::documents::Pane;
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut d, note) =
            secondary_book(&format!("secondary-sizes-{width}"), width, height, false);
        let primary = first_scene(&d.root);
        let old_primary = fs::read_to_string(&primary).unwrap();
        let (old_front, _) = project::split_frontmatter(&fs::read_to_string(&note).unwrap());
        // Foundation v1 alias files omit Secondary: F11 still has its
        // additive default fallback without migrating the shortcut file.
        d.app
            .deck
            .shortcuts
            .bindings
            .retain(|b| b.action != wros_sys::shortcuts::Action::Secondary);
        d.key(KeyCode::F(11));
        assert!(matches!(d.app.overlay, Overlay::Palette { .. }));
        d.typed("Side Research");
        d.key(KeyCode::Enter);
        assert_eq!(d.app.focus, Focus::Secondary);
        assert!(d.shows("Primary alpha"));
        assert!(d.shows("Secondary beta"));
        assert!(d.app.view_rect(Pane::Primary).height >= 4);
        assert!(d.app.view_rect(Pane::Secondary).height >= 4);
        if width <= 100 {
            assert!(d.app.view_rect(Pane::Secondary).y > d.app.view_rect(Pane::Primary).y);
        } else {
            assert!(d.app.view_rect(Pane::Secondary).x > d.app.view_rect(Pane::Primary).x);
        }
        d.press(KeyEvent::new(KeyCode::End, KeyModifiers::CONTROL));
        d.typed("Café λ — new research.");
        d.ctrl('s');
        assert_eq!(fs::read_to_string(&primary).unwrap(), old_primary);
        let saved = fs::read_to_string(&note).unwrap();
        assert!(saved.contains("Café λ — new research."));
        assert_eq!(project::split_frontmatter(&saved).0, old_front);
        assert_eq!(d.app.project.dirty_count(), 0);
    }
}

#[test]
fn wros_secondary_and_primary_have_independent_undo_selection_and_clipboard() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-independent", 120, 40, false);
    choose_secondary(&mut d, &note);
    let primary = d.app.view_editor(Pane::Primary).unwrap().text();
    let secondary = d.app.editor.text();
    d.press(KeyEvent::new(KeyCode::End, KeyModifiers::CONTROL));
    d.app.clip = "SECONDARY Ω".into();
    d.ctrl('v');
    d.press(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    assert_eq!(d.app.editor.selected_text().as_deref(), Some("Ω"));
    d.key(KeyCode::BackTab);
    assert_eq!(d.app.focus, Focus::Editor);
    assert_eq!(d.app.editor.text(), primary);
    assert_eq!(
        d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .selected_text()
            .as_deref(),
        Some("Ω")
    );
    d.press(KeyEvent::new(KeyCode::End, KeyModifiers::CONTROL));
    d.app.clip = "PRIMARY INSERT".into();
    d.ctrl('v');
    let changed_primary = d.app.editor.text();
    d.ctrl('z');
    assert_eq!(d.app.editor.text(), primary);
    d.ctrl('y');
    assert_eq!(d.app.editor.text(), changed_primary);
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.editor.selected_text().as_deref(), Some("Ω"));
    d.ctrl('c');
    assert_eq!(d.app.clip, "Ω");
    d.ctrl('z');
    assert_eq!(d.app.editor.text(), secondary);
    assert_eq!(
        d.app.view_editor(Pane::Primary).unwrap().text(),
        changed_primary
    );
    d.ctrl('y');
    assert!(d.app.editor.text().ends_with("SECONDARY Ω"));
    d.ctrl('a');
    d.ctrl('x');
    assert_eq!(d.app.editor.text(), "");
    d.ctrl('z');
    assert!(d.app.editor.text().ends_with("SECONDARY Ω"));
    d.ctrl('s');
    assert!(
        fs::read_to_string(first_scene(&d.root))
            .unwrap()
            .contains("PRIMARY INSERT")
    );
    assert!(fs::read_to_string(note).unwrap().contains("SECONDARY Ω"));
}

#[test]
fn wros_secondary_hiding_and_strict_focus_never_discard_or_focus_hidden_text() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-focus", 80, 24, false);
    choose_secondary(&mut d, &note);
    d.app.editor.select((0, 0), (0, 9));
    let selection = d.app.editor.selected_text();
    d.key(KeyCode::F(11));
    assert_eq!(
        d.app.view_rect(Pane::Secondary),
        ratatui::layout::Rect::default()
    );
    assert_eq!(
        d.app.view_editor(Pane::Secondary).unwrap().selected_text(),
        selection
    );
    for _ in 0..10 {
        d.key(KeyCode::Tab);
        assert_ne!(d.app.focus, Focus::Secondary);
    }
    d.key(KeyCode::F(11));
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.editor.selected_text(), selection);
    d.ctrl('d');
    assert!(d.app.focus_mode);
    assert_eq!(d.app.views.active, Pane::Primary);
    assert_eq!(
        d.app.view_rect(Pane::Secondary),
        ratatui::layout::Rect::default()
    );
    for _ in 0..5 {
        d.key(KeyCode::Tab);
        assert_eq!(d.app.focus, Focus::Editor);
    }
    d.key(KeyCode::F(11));
    assert!(d.app.focus_mode);
    d.ctrl('d');
    assert!(d.app.views.secondary_visible);
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.editor.selected_text(), selection);
    d.key(KeyCode::Esc); // selection first, not a hidden legacy note
    assert_eq!(d.app.overlay, Overlay::None);
    assert!(!d.app.editor.has_selection());
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
}

#[test]
fn wros_secondary_mouse_wheel_and_click_use_each_views_geometry() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-mouse", 100, 30, true);
    choose_secondary(&mut d, &note);
    let primary_rect = d.app.view_rect(Pane::Primary);
    let secondary_rect = d.app.view_rect(Pane::Secondary);
    let secondary_scroll = d.app.editor.scroll;
    d.app
        .on_scroll(primary_rect.x + 4, primary_rect.y + 3, true);
    d.draw();
    assert_eq!(d.app.focus, Focus::Secondary);
    assert!(d.app.view_editor(Pane::Primary).unwrap().scroll > 0);
    assert_eq!(d.app.editor.scroll, secondary_scroll);
    d.app.on_click(primary_rect.x + 5, primary_rect.y + 3);
    d.draw();
    assert_eq!(d.app.focus, Focus::Editor);
    let primary_cursor = (d.app.editor.cy, d.app.editor.cx);
    d.app.on_click(secondary_rect.x + 5, secondary_rect.y + 3);
    d.draw();
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(
        (
            d.app.view_editor(Pane::Primary).unwrap().cy,
            d.app.view_editor(Pane::Primary).unwrap().cx
        ),
        primary_cursor
    );
    d.app.on_drag(secondary_rect.x + 12, secondary_rect.y + 3);
    d.draw();
    assert!(d.app.editor.has_selection());
    assert!(!d.app.view_editor(Pane::Primary).unwrap().has_selection());
}

#[test]
fn wros_secondary_autosave_also_saves_a_hidden_inactive_dirty_document() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-autosave", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.app.clip = "note auto ".into();
    d.ctrl('v');
    d.key(KeyCode::F(11));
    d.app.clip = "primary auto ".into();
    d.ctrl('v');
    assert_eq!(d.app.project.dirty_count(), 2);
    d.app.last_edit = Some(std::time::Instant::now() - std::time::Duration::from_secs(3));
    d.app.autosave_tick();
    assert_eq!(d.app.project.dirty_count(), 0);
    assert!(fs::read_to_string(&note).unwrap().contains("note auto"));
    assert!(
        fs::read_to_string(first_scene(&d.root))
            .unwrap()
            .contains("primary auto")
    );
    assert_eq!(d.app.views.active, Pane::Primary);
    assert!(!grimoire_core::history::versions(&d.root, &note).is_empty());
}

#[test]
fn wros_secondary_find_replace_and_spelling_do_not_touch_primary() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-find-spell", 120, 40, false);
    choose_secondary(&mut d, &note);
    let primary = d.app.view_editor(Pane::Primary).unwrap().text();
    d.ctrl('f');
    d.typed("beta");
    assert_eq!(d.app.editor.selected_text().as_deref(), Some("beta"));
    d.key(KeyCode::Tab);
    d.typed("gamma");
    d.key(KeyCode::Enter);
    d.key(KeyCode::Esc);
    assert_eq!(d.app.focus, Focus::Secondary);
    assert!(d.app.editor.text().contains("gamma"));
    assert!(!d.app.editor.text().contains("beta"));
    d.ctrl('z');
    assert!(d.app.editor.text().contains("beta"));
    d.app.load_speller_now();
    d.app.editor.place(0, 0);
    d.app.clip = "definately ".into();
    d.ctrl('v');
    d.app.editor.place(0, 4);
    d.key(KeyCode::F(8));
    assert!(matches!(d.app.overlay, Overlay::Spelling { .. }));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.view_editor(Pane::Primary).unwrap().text(), primary);
}

#[test]
fn wros_secondary_duplicate_selection_focuses_owner_instead_of_cloning_buffer() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-owner", 120, 40, false);
    choose_secondary(&mut d, &note);
    let p = first_scene(&d.root);
    let before = d.app.editor.text();
    d.app.editor.select((0, 2), (0, 8));
    d.app.run_action(palette::Action::EditSecondary(p.clone()));
    d.draw();
    assert_eq!(d.app.focus, Focus::Editor);
    assert_eq!(d.app.view_editor(Pane::Secondary).unwrap().text(), before);
    d.app.run_action(palette::Action::Open(note.clone()));
    d.draw();
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.editor.selected_text().as_deref(), Some("condar"));
    assert_eq!(
        d.app.project.nodes[d.app.view_open(Pane::Primary).unwrap()].path,
        p
    );
    d.app.ensure_document_claims().unwrap();
}

#[test]
fn wros_secondary_conflict_keeps_external_version_and_local_copy_without_reflush() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-conflict", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.app.clip = "Local secondary draft. ".into();
    d.ctrl('v');
    d.key(KeyCode::BackTab);
    d.app.clip = "Local primary draft. ".into();
    d.ctrl('v');
    fs::write(
        &note,
        "---\ntitle: Side Research\nexternal: retained\n---\n\nExternal secondary revision.\n",
    )
    .unwrap();
    d.ctrl('s');
    assert!(
        fs::read_to_string(&note)
            .unwrap()
            .contains("External secondary revision.")
    );
    let copies = grimoire_core::sync::copies_of(&note);
    assert_eq!(copies.len(), 1);
    assert!(
        fs::read_to_string(&copies[0].0)
            .unwrap()
            .contains("Local secondary draft.")
    );
    assert!(
        d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("External secondary revision.")
    );
    assert!(
        fs::read_to_string(first_scene(&d.root))
            .unwrap()
            .contains("Local primary draft.")
    );
    d.app.check_documents_now();
    d.draw();
    d.ctrl('s');
    assert_eq!(grimoire_core::sync::copies_of(&note).len(), 1);
    assert!(
        d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("External secondary revision.")
    );
}

#[test]
fn wros_secondary_clean_external_adoption_and_tree_reload_preserve_other_selection() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-external", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.key(KeyCode::BackTab);
    d.app.editor.select((0, 1), (0, 5));
    let selection = d.app.editor.selected_text();
    fs::write(
        &note,
        "---\ntitle: Side Research\n---\n\nA clean external revision.\n",
    )
    .unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    assert!(
        d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("clean external")
    );
    assert_eq!(d.app.editor.selected_text(), selection);
    let extra = d.root.join("notes/extra.md");
    fs::write(extra, "An additional note.\n").unwrap();
    d.app.check_documents_now();
    d.draw();
    assert_eq!(d.app.editor.selected_text(), selection);
    assert!(
        d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("clean external")
    );
}

#[test]
fn wros_secondary_failed_save_blocks_replacement_and_retains_both_recovery_copies() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-save-fail", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.app.clip = "Unsaved secondary. ".into();
    d.ctrl('v');
    d.key(KeyCode::BackTab);
    d.app.clip = "Unsaved primary. ".into();
    d.ctrl('v');
    let secondary_index = d.app.view_open(Pane::Secondary);
    let backup = note.with_extension("fixture-backup");
    fs::rename(&note, &backup).unwrap();
    fs::create_dir(&note).unwrap();
    d.ctrl('s');
    assert!(matches!(d.app.save_state, app::SaveState::Failed(_)));
    let primary = first_scene(&d.root);
    let kept = recovery::dir(&d.root);
    assert!(
        fs::read_to_string(kept.join(primary.strip_prefix(&d.root).unwrap()))
            .unwrap()
            .contains("Unsaved primary.")
    );
    assert!(
        fs::read_to_string(kept.join(note.strip_prefix(&d.root).unwrap()))
            .unwrap()
            .contains("Unsaved secondary.")
    );
    let third = d
        .app
        .project
        .nodes
        .iter()
        .position(|n| {
            n.kind == grimoire_core::project::Kind::Scene && n.path != primary && n.path != note
        })
        .unwrap();
    d.app.open_secondary_node(third);
    assert_eq!(d.app.view_open(Pane::Secondary), secondary_index);
    d.ctrl('q');
    assert!(!d.left);
    assert!(d.armed);
    assert!(
        d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("Unsaved secondary.")
    );
    fs::remove_dir(&note).unwrap();
    fs::rename(&backup, &note).unwrap();
    assert!(d.app.commit_saves());
    assert!(
        fs::read_to_string(&primary)
            .unwrap()
            .contains("Unsaved primary.")
    );
    assert!(
        fs::read_to_string(&note)
            .unwrap()
            .contains("Unsaved secondary.")
    );
}

#[test]
fn wros_secondary_workspace_restart_restores_both_selections_free_scroll_size_and_focus() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-restart", 120, 40, true);
    choose_secondary(&mut d, &note);
    d.app.with_editor_view(Pane::Primary, |a| {
        a.editor.select((12, 8), (9, 4));
    });
    d.app.editor.select((10, 3), (8, 7));
    // Scroll deliberately away from both cursors, then save those views.
    d.app.scroll_editor_view(Pane::Primary, true, 45);
    d.app.scroll_editor_view(Pane::Secondary, true, 38);
    d.app.deck.state.current_mut().secondary_percent = 55;
    d.draw();
    let primary = d.app.view_position(Pane::Primary).unwrap();
    let secondary = d.app.view_position(Pane::Secondary).unwrap();
    assert!(primary.scroll > primary.line);
    assert!(secondary.scroll > secondary.line);
    assert!(d.app.try_quit());
    let mut reopened = Desk::open(d.root.clone(), 120, 40);
    reopened.app.init_wros(true);
    reopened.draw();
    assert_eq!(reopened.app.deck.state.version, 3);
    assert_eq!(reopened.app.view_position(Pane::Primary).unwrap(), primary);
    assert_eq!(
        reopened.app.view_position(Pane::Secondary).unwrap(),
        secondary
    );
    assert_eq!(reopened.app.focus, Focus::Secondary);
    assert_eq!(reopened.app.deck.state.current().secondary_percent, 55);
    assert!(reopened.app.views.secondary_visible);
}

#[test]
fn wros_secondary_restore_never_overrides_a_newer_primary_resume_record() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-newer-resume", 120, 40, true);
    choose_secondary(&mut d, &note);
    d.app
        .with_editor_view(Pane::Primary, |a| a.editor.place(9, 4));
    d.app.editor.select((6, 1), (7, 3));
    let secondary = d.app.view_position(Pane::Secondary).unwrap();
    d.app.save_deck();
    let record = grimoire_core::resume::Resume {
        scene: grimoire_core::resume::relative(&d.root, &first_scene(&d.root)),
        line: 40,
        column: 2,
        machine: "another fixture writer".into(),
        when: chrono::Local::now(),
    };
    grimoire_core::resume::write(&d.root, &record, "Scene One", "").unwrap();
    let mut reopened = Desk::open(d.root.clone(), 120, 40);
    reopened.app.init_wros(true);
    reopened.draw();
    assert_eq!(reopened.app.view_editor(Pane::Primary).unwrap().cy, 40);
    assert_eq!(reopened.app.view_editor(Pane::Primary).unwrap().cx, 2);
    assert_eq!(
        reopened
            .app
            .view_editor(Pane::Primary)
            .unwrap()
            .selection_anchor(),
        None
    );
    assert_eq!(
        reopened.app.view_position(Pane::Secondary).unwrap(),
        secondary
    );
    assert_eq!(reopened.app.focus, Focus::Editor);
}

#[test]
fn wros_secondary_workspace_can_swap_roles_without_duplicate_editors_or_lost_undo() {
    use app::wros::Page;
    use grimoire_core::{documents::Pane, workspaces::Position};
    let (mut d, note) = secondary_book("secondary-role-swap", 120, 40, false);
    choose_secondary(&mut d, &note);
    let primary = first_scene(&d.root);
    d.app.clip = "NOTE HISTORY ".into();
    d.ctrl('v');
    let note_text = d.app.editor.text();
    d.key(KeyCode::BackTab);
    d.app.editor.select((0, 1), (0, 5));
    let primary_position = d.app.view_position(Pane::Primary).unwrap();
    let plan = &mut d.app.deck.state.workspaces[1];
    plan.primary = Position {
        document: Some(note.strip_prefix(&d.root).unwrap().to_path_buf()),
        ..Position::default()
    };
    plan.secondary = Some(Position {
        document: Some(primary.strip_prefix(&d.root).unwrap().to_path_buf()),
        ..Position::default()
    });
    plan.secondary_visible = true;
    plan.secondary_percent = 60;
    plan.active_editor = Pane::Primary;
    d.app.overlay = Overlay::Deck(Page::Workspaces { sel: 1 });
    d.key(KeyCode::Enter);
    assert_eq!(
        d.app.project.nodes[d.app.view_open(Pane::Primary).unwrap()].path,
        note
    );
    assert_eq!(
        d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()].path,
        primary
    );
    assert_eq!(d.app.view_editor(Pane::Primary).unwrap().text(), note_text);
    d.ctrl('z');
    assert!(!d.app.editor.text().contains("NOTE HISTORY"));
    d.ctrl('y');
    assert_eq!(d.app.editor.text(), note_text);
    d.app.ensure_document_claims().unwrap();
    d.app.overlay = Overlay::Deck(Page::Workspaces { sel: 0 });
    d.key(KeyCode::Enter);
    assert_eq!(
        d.app.view_position(Pane::Primary).unwrap(),
        primary_position
    );
    assert_eq!(
        d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()].path,
        note
    );
    assert_eq!(
        d.app.view_editor(Pane::Secondary).unwrap().text(),
        note_text
    );
}

#[test]
fn wros_secondary_book_wide_replace_and_undo_update_inactive_buffers_too() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-replace-book", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.key(KeyCode::BackTab);
    d.ctrl('f');
    d.typed("here");
    d.ctrl('f');
    assert!(matches!(d.app.overlay, Overlay::FindBook { .. }));
    d.key(KeyCode::Tab);
    d.typed("there");
    d.ctrl('r');
    d.key(KeyCode::Char('y'));
    for pane in [Pane::Primary, Pane::Secondary] {
        assert!(d.app.view_editor(pane).unwrap().text().contains("there."));
    }
    d.ctrl('z');
    for pane in [Pane::Primary, Pane::Secondary] {
        assert!(!d.app.view_editor(pane).unwrap().text().contains("there."));
    }
    d.ctrl('y');
    for pane in [Pane::Primary, Pane::Secondary] {
        assert!(d.app.view_editor(pane).unwrap().text().contains("there."));
    }
    d.ctrl('s');
    assert!(fs::read_to_string(note).unwrap().contains("there."));
}

#[cfg(unix)]
#[test]
fn wros_secondary_external_alias_change_pauses_save_and_disk_adoption_without_data_loss() {
    use grimoire_core::documents::Pane;
    use std::os::unix::fs::symlink;
    let (mut d, note) = secondary_book("secondary-alias-change", 120, 40, false);
    choose_secondary(&mut d, &note);
    let original_note = fs::read_to_string(&note).unwrap();
    let primary = first_scene(&d.root);
    let original_primary = fs::read_to_string(&primary).unwrap();
    d.app.clip = "Unique secondary changes. ".into();
    d.ctrl('v');
    d.key(KeyCode::BackTab);
    d.app.clip = "Unique primary changes. ".into();
    d.ctrl('v');
    let secondary_text = d.app.view_editor(Pane::Secondary).unwrap().text();
    fs::remove_file(&note).unwrap();
    symlink(&primary, &note).unwrap();
    d.app.check_documents_now();
    d.draw();
    d.ctrl('s');
    assert!(matches!(d.app.save_state, app::SaveState::Failed(_)));
    assert_eq!(
        d.app.view_editor(Pane::Secondary).unwrap().text(),
        secondary_text
    );
    assert!(d.app.editor.text().contains("Unique primary changes."));
    assert_eq!(fs::read_to_string(&primary).unwrap(), original_primary);
    assert!(grimoire_core::sync::copies_of(&note).is_empty());
    let primary_index = d.app.view_open(Pane::Primary);
    let third = d
        .app
        .project
        .nodes
        .iter()
        .find(|n| {
            n.kind == grimoire_core::project::Kind::Scene && n.path != primary && n.path != note
        })
        .unwrap()
        .path
        .clone();
    d.app.run_action(palette::Action::Open(third));
    d.draw();
    assert_eq!(d.app.view_open(Pane::Primary), primary_index);
    assert!(
        d.app
            .view_editor(Pane::Primary)
            .unwrap()
            .text()
            .contains("Unique primary changes.")
    );
    fs::remove_file(&note).unwrap();
    fs::write(&note, original_note).unwrap();
    assert!(d.app.commit_saves());
    assert!(
        fs::read_to_string(&note)
            .unwrap()
            .contains("Unique secondary changes.")
    );
    assert!(
        fs::read_to_string(&primary)
            .unwrap()
            .contains("Unique primary changes.")
    );
}

#[test]
fn wros_secondary_rename_and_trash_leave_primary_safe_and_keep_undo_recoverable() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-rename-trash", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.app.clip = "Keep this note edit. ".into();
    d.ctrl('v');
    let primary = first_scene(&d.root);
    let primary_text = fs::read_to_string(&primary).unwrap();
    d.app.run_action(palette::Action::Rename);
    d.draw();
    d.typed("Renamed research");
    d.key(KeyCode::Enter);
    let renamed = d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()]
        .path
        .clone();
    assert_ne!(renamed, note);
    assert!(renamed.is_file());
    assert!(
        d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("Keep this note edit.")
    );
    d.app.ensure_document_claims().unwrap();
    d.app.run_action(palette::Action::Delete);
    d.draw();
    d.key(KeyCode::Char('y'));
    assert_eq!(d.app.view_open(Pane::Secondary), None);
    assert_eq!(fs::read_to_string(&primary).unwrap(), primary_text);
    assert!(!renamed.exists());
    assert!(in_trash(&d.root, "Keep this note edit."));
    d.ctrl('z');
    assert!(renamed.is_file());
    d.app.run_action(palette::Action::EditSecondary(renamed));
    d.draw();
    d.ctrl('z');
    assert!(!d.app.editor.text().contains("Keep this note edit."));
    assert_eq!(
        d.app.project.nodes[d.app.view_open(Pane::Primary).unwrap()].path,
        primary
    );
}

#[test]
fn wros_secondary_resize_never_types_into_a_hidden_view_and_preserves_its_buffer() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-resize", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.app.clip = "Survives resize. ".into();
    d.ctrl('v');
    d.app.editor.select((0, 1), (0, 6));
    let text = d.app.editor.text();
    let selection = d.app.editor.selected_text();
    d.term = Terminal::new(TestBackend::new(60, 8)).unwrap();
    d.draw();
    assert!(!d.app.views.secondary_room);
    assert_ne!(d.app.focus, Focus::Secondary);
    assert_eq!(
        d.app.view_rect(Pane::Secondary),
        ratatui::layout::Rect::default()
    );
    for _ in 0..6 {
        d.key(KeyCode::Tab);
        assert_ne!(d.app.focus, Focus::Secondary);
    }
    assert_eq!(d.app.view_editor(Pane::Secondary).unwrap().text(), text);
    d.term = Terminal::new(TestBackend::new(160, 50)).unwrap();
    d.draw();
    d.key(KeyCode::F(11));
    d.key(KeyCode::F(11));
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.editor.selected_text(), selection);
    d.ctrl('z');
    assert!(!d.app.editor.text().contains("Survives resize."));
}

#[test]
fn wros_secondary_crash_rescue_and_recovery_restore_both_original_documents() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-crash-recovery", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.app.clip = "Recovered secondary text. ".into();
    d.ctrl('v');
    d.key(KeyCode::BackTab);
    d.app.clip = "Recovered primary text. ".into();
    d.ctrl('v');
    d.app.save_deck();
    d.app.rescue();
    // Simulate the original process going away: a new App reads only files.
    let mut restarted = Desk::open(d.root.clone(), 120, 40);
    restarted.app.init_wros(true);
    restarted.draw();
    let Overlay::Recover { items, .. } = &restarted.app.overlay else {
        panic!("both drafts must be offered");
    };
    assert_eq!(items.len(), 2);
    restarted.key(KeyCode::Enter);
    assert_eq!(restarted.app.overlay, Overlay::None);
    assert!(
        restarted
            .app
            .view_editor(Pane::Primary)
            .unwrap()
            .text()
            .contains("Recovered primary text.")
    );
    assert!(
        restarted
            .app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("Recovered secondary text.")
    );
    assert!(
        fs::read_to_string(&note)
            .unwrap()
            .contains("Recovered secondary text.")
    );
    assert!(
        fs::read_to_string(first_scene(&d.root))
            .unwrap()
            .contains("Recovered primary text.")
    );
    assert!(recovery::pending(&Project::load(&d.root).unwrap()).is_empty());
}

#[test]
fn wros_secondary_tutorial_requires_a_real_demo_edit_not_opening_or_navigation() {
    let root = std::env::temp_dir().join(format!(
        "grimoire-secondary-tutorial-{}",
        std::process::id()
    ));
    grimoire_core::tutorial::create_demo(&root).unwrap();
    let mut d = Desk::open(root, 80, 24);
    d.app.deck.progress.start(13).unwrap();
    d.key(KeyCode::F(11));
    d.typed("Other Door");
    d.key(KeyCode::Enter);
    assert_eq!(d.app.focus, Focus::Secondary);
    assert!(!d.app.deck.progress.completed.contains(&13));
    d.key(KeyCode::Right);
    assert!(!d.app.deck.progress.completed.contains(&13));
    d.typed("My secondary sentence. ");
    assert!(d.app.deck.progress.completed.contains(&13));
    assert!(
        grimoire_core::tutorial::Store::load(&d.root)
            .unwrap()
            .progress
            .completed
            .contains(&13)
    );
    d.app.deck.progress.start(13).unwrap();
    d.app.clip = "A pasted exercise sentence.".into();
    d.ctrl('v');
    assert!(d.app.deck.progress.completed.contains(&13));
}

#[test]
fn wros_secondary_tutorial_will_not_launch_a_writing_exercise_in_the_real_novel() {
    use app::wros::Page;
    let (mut d, note) = secondary_book("secondary-no-real-tutorial", 120, 40, false);
    let before = fs::read_to_string(first_scene(&d.root)).unwrap();
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 13 });
    d.key(KeyCode::Enter);
    assert!(d.app.deck.note.contains("safe demo"));
    assert_eq!(d.app.deck.progress.active, None);
    assert!(!d.app.views.secondary_visible);
    assert_eq!(fs::read_to_string(first_scene(&d.root)).unwrap(), before);
    assert!(note.is_file());
}

#[test]
fn wros_secondary_external_rename_follows_both_views_and_preserves_clean_selections() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-external-rename", 120, 40, false);
    choose_secondary(&mut d, &note);
    d.app.editor.select((0, 2), (0, 7));
    let selection = d.app.editor.selected_text();
    let renamed = note.with_file_name("externally-renamed.md");
    fs::rename(&note, &renamed).unwrap();
    d.key(KeyCode::BackTab);
    d.app.check_documents_now();
    d.draw();
    assert_eq!(
        d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()].path,
        renamed
    );
    assert_eq!(
        d.app.view_editor(Pane::Secondary).unwrap().selected_text(),
        selection
    );
    let primary = first_scene(&d.root);
    let moved = primary.with_file_name("externally-moved.md");
    fs::rename(primary, &moved).unwrap();
    d.app.check_documents_now();
    d.draw();
    assert_eq!(
        d.app.project.nodes[d.app.view_open(Pane::Primary).unwrap()].path,
        moved
    );
    assert!(d.app.editor.text().contains("Primary alpha"));
    d.app.ensure_document_claims().unwrap();
    d.ctrl('s');
}

#[test]
fn wros_secondary_dirty_external_rename_parks_local_words_instead_of_overwriting_moved_file() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-dirty-rename", 120, 40, false);
    choose_secondary(&mut d, &note);
    let external = fs::read_to_string(&note).unwrap();
    d.app.clip = "Dirty words before rename. ".into();
    d.ctrl('v');
    d.key(KeyCode::BackTab);
    let moved = note.with_file_name("moved-while-typing.md");
    fs::rename(&note, &moved).unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    assert_eq!(fs::read_to_string(&moved).unwrap(), external);
    assert!(in_trash(&d.root, "Dirty words before rename."));
    assert_eq!(
        d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()].path,
        moved
    );
    assert!(
        !d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("Dirty words before rename.")
    );
    d.ctrl('s');
    assert_eq!(fs::read_to_string(moved).unwrap(), external);
}

#[test]
fn wros_secondary_ambiguous_external_move_never_attaches_to_an_arbitrary_duplicate() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-ambiguous-rename", 120, 40, false);
    choose_secondary(&mut d, &note);
    let moved = note.with_file_name("first-copy.md");
    let duplicate = note.with_file_name("second-copy.md");
    fs::rename(&note, &moved).unwrap();
    fs::copy(&moved, &duplicate).unwrap();
    let before = fs::read(&moved).unwrap();
    d.app.check_documents_now();
    d.draw();
    assert_eq!(d.app.view_open(Pane::Secondary), None);
    assert_ne!(d.app.focus, Focus::Secondary);
    d.typed("This cannot silently change a guessed note. ");
    d.ctrl('s');
    assert_eq!(fs::read(moved).unwrap(), before);
    assert_eq!(fs::read(duplicate).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn wros_secondary_existing_symlink_and_hardlink_aliases_focus_the_owner() {
    use grimoire_core::documents::Pane;
    use std::os::unix::fs::symlink;
    let (mut d, note) = secondary_book("secondary-known-aliases", 120, 40, false);
    choose_secondary(&mut d, &note);
    let primary = first_scene(&d.root);
    let symlink_path = d.root.join("notes/primary-symbolic-alias.md");
    let hardlink_path = d.root.join("notes/primary-hard-alias.md");
    symlink(&primary, &symlink_path).unwrap();
    fs::hard_link(&primary, &hardlink_path).unwrap();
    d.app.check_documents_now();
    d.draw();
    for alias in [symlink_path, hardlink_path] {
        d.app.activate_editor(Pane::Secondary);
        d.app
            .run_action(palette::Action::EditSecondary(alias.clone()));
        d.draw();
        assert_eq!(d.app.focus, Focus::Editor);
        d.app.editor.select((0, 2), (0, 7));
        let position = d.app.view_position(Pane::Primary).unwrap();
        d.app.run_action(palette::Action::Open(alias));
        d.draw();
        assert_eq!(d.app.view_position(Pane::Primary).unwrap(), position);
        assert_eq!(
            d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()].path,
            note
        );
        assert_eq!(
            d.app.project.nodes[d.app.view_open(Pane::Primary).unwrap()].path,
            primary
        );
    }
}

#[test]
fn wros_secondary_and_primary_refuse_non_utf8_edits_and_never_rewrite_lossy_bytes() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-read-only", 120, 40, false);
    choose_secondary(&mut d, &note);
    let primary = first_scene(&d.root);
    let invalid = b"Not UTF8 \xff raw bytes.\n";
    fs::write(&primary, invalid).unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    d.key(KeyCode::BackTab);
    d.typed("MUST NOT SAVE");
    assert!(d.app.msg.contains("UTF-8"));
    d.ctrl('s');
    assert_eq!(fs::read(&primary).unwrap(), invalid);
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Secondary);
    fs::write(&note, invalid).unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    d.typed("ALSO MUST NOT SAVE");
    assert!(d.app.msg.contains("UTF-8"));
    d.ctrl('s');
    assert_eq!(fs::read(&note).unwrap(), invalid);
    let secondary_index = d.app.view_open(Pane::Secondary).unwrap();
    d.app.run_action(palette::Action::Open(note.clone()));
    d.draw();
    assert_eq!(d.app.view_open(Pane::Secondary), Some(secondary_index));
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_ne!(d.app.view_open(Pane::Primary), Some(secondary_index));
    #[cfg(unix)]
    {
        let alias = d.root.join("notes/read-only-note-alias.md");
        fs::hard_link(&note, &alias).unwrap();
        d.app.check_documents_now();
        d.draw();
        let secondary_index = d.app.view_open(Pane::Secondary).unwrap();
        d.app.run_action(palette::Action::Open(alias.clone()));
        d.draw();
        assert_eq!(d.app.focus, Focus::Secondary);
        assert_ne!(d.app.view_open(Pane::Primary), Some(secondary_index));
        fs::write(&note, "Now valid UTF-8 text.\n").unwrap();
        d.app.check_documents_now();
        d.app.check_documents_now();
        d.draw();
        d.app.run_action(palette::Action::Open(alias));
        d.draw();
        assert_eq!(d.app.focus, Focus::Secondary);
        assert_eq!(d.app.view_open(Pane::Secondary), Some(secondary_index));
        d.typed("Accepted UTF-8 edit. ");
        d.ctrl('s');
        assert!(
            fs::read_to_string(&note)
                .unwrap()
                .contains("Accepted UTF-8 edit.")
        );
    }
    assert_eq!(fs::read(primary).unwrap(), invalid);
}

#[test]
fn wros_secondary_settling_an_open_conflict_copy_closes_it_before_trashing() {
    use grimoire_core::documents::Pane;
    let (root, original, copy) = conflicted("secondary-settle-open-copy");
    let mut d = Desk::open(root, 140, 42);
    d.app.run_action(palette::Action::Open(original.clone()));
    d.draw();
    choose_secondary(&mut d, &copy);
    let copy_text = d.app.editor.text();
    d.app.open_conflicts();
    d.draw();
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::Settle { .. }));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.view_open(Pane::Secondary), None);
    assert_ne!(d.app.focus, Focus::Secondary);
    assert!(!copy.exists());
    assert!(
        fs::read_to_string(&original)
            .unwrap()
            .contains(copy_text.trim())
    );
    d.ctrl('z');
    assert!(copy.is_file());
}

#[test]
fn wros_secondary_history_restore_refuses_non_utf8_and_cannot_replace_the_other_view() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("secondary-history-read-only", 120, 40, false);
    choose_secondary(&mut d, &note);
    let primary = d.app.view_editor(Pane::Primary).unwrap().text();
    grimoire_core::history::snapshot(&d.root, &note, "An old valid UTF-8 draft.\n", None).unwrap();
    let invalid = b"Undecodable \xff note.\n";
    fs::write(&note, invalid).unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    d.app.run_action(palette::Action::History);
    d.draw();
    assert!(matches!(d.app.overlay, Overlay::History { .. }));
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("UTF-8"));
    assert_eq!(fs::read(note).unwrap(), invalid);
    assert_eq!(d.app.view_editor(Pane::Primary).unwrap().text(), primary);
}

#[test]
fn wros_secondary_recovery_refuses_non_utf8_without_discarding_the_kept_draft() {
    let (mut d, note) = secondary_book("secondary-recovery-non-utf8", 120, 40, false);
    choose_secondary(&mut d, &note);
    recovery::keep(&d.root, &note, "Unique recovered note words.\n").unwrap();
    let invalid = b"Raw \xff bytes are still here.\n";
    fs::write(&note, invalid).unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    let items = recovery::pending(&d.app.project);
    assert_eq!(items.len(), 1);
    let kept = items[0].file.clone();
    d.app.overlay = Overlay::Recover { items, sel: 0 };
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("left in recovery"));
    assert_eq!(fs::read(&note).unwrap(), invalid);
    assert!(
        fs::read_to_string(kept)
            .unwrap()
            .contains("Unique recovered note words.")
    );
}

// ---- Metadata-only sticky references (M4a) -------------------------------
fn pin_document(d: &mut Desk, source: &Path) -> u64 {
    d.app
        .run_action(palette::Action::PinDocument(source.to_path_buf()));
    d.draw();
    assert_eq!(d.app.overlay, Overlay::Pins, "{}", d.app.msg);
    d.app.pins.state().selected.unwrap()
}

#[test]
fn wros_pins_real_source_edit_save_and_undo_at_all_four_sizes() {
    use grimoire_core::documents::Pane;
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut d, note) = secondary_book(&format!("pins-size-{w}"), w, h, true);
        let primary = first_scene(&d.root);
        let primary_before = fs::read(&primary).unwrap();
        let note_before = fs::read(&note).unwrap();
        let id = pin_document(&mut d, &note);
        assert!(d.shows("Secondary paragraph 0."), "{}", d.rows().join("\n"));
        let position = d.app.view_position(Pane::Primary).unwrap();
        d.key(KeyCode::PageDown);
        assert_eq!(d.app.pins.state().pins[0].scroll, 3);
        assert_eq!(d.app.view_position(Pane::Primary).unwrap(), position);
        let metadata = fs::read_to_string(grimoire_core::pins::Store::path(&d.root)).unwrap();
        assert!(!metadata.contains("Secondary paragraph"));
        assert!(!metadata.contains("unknown: 'a: b'"));
        assert_eq!(fs::read(&note).unwrap(), note_before);
        d.key(KeyCode::Enter);
        assert_eq!(d.app.focus, Focus::Secondary, "{}", d.app.msg);
        d.app.clip = "Pin source changes here. ".into();
        d.ctrl('v');
        d.ctrl('s');
        assert!(
            fs::read_to_string(&note)
                .unwrap()
                .contains("Pin source changes here.")
        );
        assert!(
            fs::read_to_string(&note)
                .unwrap()
                .contains("unknown: 'a: b'")
        );
        assert_eq!(fs::read(&primary).unwrap(), primary_before);
        assert!(
            d.app
                .pin_body(id)
                .unwrap()
                .contains("Pin source changes here.")
        );
        d.ctrl('z');
        d.ctrl('s');
        assert_eq!(fs::read(&note).unwrap(), note_before);
    }
}

#[test]
fn wros_pins_duplicate_cards_scroll_independently_and_keep_both_editors_positions() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("pins-independent", 160, 50, true);
    choose_secondary(&mut d, &note);
    d.app.editor.select((8, 1), (8, 7));
    d.draw();
    d.app.activate_editor(Pane::Primary);
    d.app.editor.select((5, 2), (5, 9));
    d.draw();
    let first = pin_document(&mut d, &note);
    let second = pin_document(&mut d, &note);
    d.key(KeyCode::Esc);
    d.draw();
    assert!(d.app.pins.rect.width > 0);
    let primary = d.app.view_position(Pane::Primary).unwrap();
    let secondary = d.app.view_position(Pane::Secondary).unwrap();
    let focus = d.app.focus;
    let rect = d
        .app
        .pins
        .hits
        .iter()
        .find(|(id, _)| *id == first)
        .unwrap()
        .1;
    d.app.on_scroll(rect.x + 1, rect.y + 2, true);
    d.draw();
    assert_eq!(
        d.app
            .pins
            .state()
            .pins
            .iter()
            .find(|p| p.id == first)
            .unwrap()
            .scroll,
        3
    );
    assert_eq!(
        d.app
            .pins
            .state()
            .pins
            .iter()
            .find(|p| p.id == second)
            .unwrap()
            .scroll,
        0
    );
    assert_eq!(d.app.focus, focus);
    assert_eq!(d.app.view_position(Pane::Primary).unwrap(), primary);
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), secondary);
    d.app.on_click(rect.x + 1, rect.y + 1);
    d.draw();
    assert_eq!(d.app.focus, Focus::Pins);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), secondary);
}

#[test]
fn wros_pins_narrow_tiny_and_strict_focus_hide_without_losing_cards() {
    let (mut d, note) = secondary_book("pins-fallback", 160, 50, true);
    pin_document(&mut d, &note);
    d.key(KeyCode::Esc);
    d.draw();
    let rect = d.app.pins.hits[0].1;
    d.app.on_click(rect.x + 1, rect.y + 1);
    d.draw();
    assert_eq!(d.app.focus, Focus::Pins);
    let state = d.app.pins.state().clone();
    d.term = Terminal::new(TestBackend::new(60, 8)).unwrap();
    d.draw();
    assert_eq!(d.app.pins.rect, ratatui::layout::Rect::default());
    assert_ne!(d.app.focus, Focus::Pins);
    for _ in 0..10 {
        d.key(KeyCode::Tab);
        assert_ne!(d.app.focus, Focus::Pins);
    }
    assert_eq!(d.app.pins.state(), &state);
    d.app.run_action(palette::Action::Pinboard);
    d.draw();
    assert!(d.shows("Pinboard"));
    d.key(KeyCode::Esc);
    d.term = Terminal::new(TestBackend::new(160, 50)).unwrap();
    d.draw();
    d.ctrl('d');
    assert!(d.app.focus_mode);
    assert_eq!(d.app.pins.rect, ratatui::layout::Rect::default());
    for _ in 0..5 {
        d.key(KeyCode::Tab);
        assert_ne!(d.app.focus, Focus::Pins);
    }
    d.ctrl('d');
    assert!(d.app.pins.rect.width > 0);
    assert_eq!(d.app.pins.state(), &state);
}

#[test]
fn wros_pins_presentation_order_archive_trash_and_restart_are_metadata_only() {
    use grimoire_core::pins::{Color, Life, Store};
    let (mut d, note) = secondary_book("pins-persist", 160, 50, true);
    let original = fs::read(&note).unwrap();
    let a = pin_document(&mut d, &note);
    let b = pin_document(&mut d, &note);
    d.key(KeyCode::PageDown);
    d.key(KeyCode::Char('c'));
    d.key(KeyCode::Char('g'));
    d.typed("Ideas");
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('+'));
    d.key(KeyCode::Char(']'));
    d.key(KeyCode::Char(' '));
    d.key(KeyCode::Char('K'));
    let pin = &d.app.pins.state().pins[0];
    assert_eq!(pin.id, b);
    assert_eq!(pin.scroll, 3);
    assert_eq!(pin.category, "Ideas");
    assert_eq!(pin.color, Color::Amber);
    assert_eq!(pin.height, 10);
    assert!(pin.collapsed);
    assert_eq!(d.app.pins.state().sidebar_width, 32);
    d.key(KeyCode::Char('a'));
    assert_eq!(d.app.pins.state().pins[0].life, Life::Archived);
    d.key(KeyCode::Tab);
    d.key(KeyCode::Char('d'));
    assert_eq!(d.app.pins.state().pins[0].life, Life::Trashed);
    d.key(KeyCode::Tab);
    d.key(KeyCode::Char('u'));
    assert_eq!(d.app.pins.state().pins[0].life, Life::Active);
    assert_eq!(d.app.pins.state().pins[1].id, a);
    assert_eq!(fs::read(&note).unwrap(), original);
    let state = d.app.pins.state().clone();
    assert_eq!(Store::load(&d.root).unwrap().state, state);
    let reopened = Desk::open(d.root.clone(), 160, 50);
    assert_eq!(reopened.app.pins.state(), &state);
}

#[test]
fn wros_pins_unknown_corrupt_and_future_metadata_are_preserved_not_reset() {
    use grimoire_core::pins::{State, Store};
    let (mut d, note) = secondary_book("pins-invalid", 120, 40, false);
    let path = Store::path(&d.root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let future = State {
        version: 99,
        ..State::default()
    };
    let mut unknown = serde_json::to_value(State::default()).unwrap();
    unknown["future"] = true.into();
    for original in [
        "not JSON".into(),
        serde_json::to_string(&future).unwrap(),
        unknown.to_string(),
    ] {
        fs::write(&path, &original).unwrap();
        d.app.pins = app::pins::Pins::load(&d.root);
        d.app.run_action(palette::Action::Pinboard);
        d.draw();
        assert!(d.app.pins.warning.contains("preserved"));
        d.app.run_action(palette::Action::PinDocument(note.clone()));
        d.draw();
        assert_eq!(d.app.overlay, Overlay::Pins);
        assert!(d.app.pins.state().pins.is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}

#[test]
fn wros_pins_external_metadata_conflict_rolls_back_until_explicit_reload() {
    use grimoire_core::pins::Store;
    let (mut d, note) = secondary_book("pins-conflict", 120, 40, true);
    pin_document(&mut d, &note);
    let old = d.app.pins.state().clone();
    let path = Store::path(&d.root);
    let mut external = old.clone();
    external.pins[0].category = "Other writer".into();
    let text = serde_json::to_string_pretty(&external).unwrap();
    fs::write(&path, &text).unwrap();
    // A real change (the card's height) meets the guard; scrolling writes nothing.
    d.key(KeyCode::Char('+'));
    assert_eq!(d.app.pins.state(), &old);
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert!(d.app.pins.warning.contains("NOT saved"));
    d.key(KeyCode::Char('R'));
    assert_eq!(d.app.pins.state(), &external);
    assert!(d.app.pins.warning.is_empty());
    d.key(KeyCode::PageDown);
    d.app.pins.flush();
    assert_eq!(Store::load(&d.root).unwrap().state.pins[0].scroll, 3);
}

#[test]
fn wros_pins_metadata_write_failure_keeps_previous_cards_and_manuscripts() {
    let (mut d, note) = secondary_book("pins-write-fail", 120, 40, true);
    pin_document(&mut d, &note);
    let original = fs::read(&note).unwrap();
    let old = d.app.pins.state().clone();
    let dir = d.root.join(".grimoire/writingdeck");
    let parked = dir.with_extension("kept");
    fs::rename(&dir, &parked).unwrap();
    fs::write(&dir, "directory unavailable").unwrap();
    d.key(KeyCode::Char('+'));
    assert_eq!(d.app.pins.state(), &old);
    assert!(d.app.pins.warning.contains("NOT saved"));
    assert_eq!(fs::read(&note).unwrap(), original);
    fs::remove_file(&dir).unwrap();
    fs::rename(&parked, &dir).unwrap();
    d.key(KeyCode::Char('R'));
    d.key(KeyCode::PageDown);
    assert_eq!(d.app.pins.state().pins[0].scroll, 3);
}

#[test]
fn wros_pins_unique_heading_tracks_insertions_and_missing_or_duplicate_is_explicit() {
    use grimoire_core::pins::{Mode, Resolution};
    let (mut d, note) = secondary_book("pins-heading", 120, 40, true);
    fs::write(
        &note,
        format!(
            "## Plan\n{}",
            (0..60).map(|i| format!("Step {i}.\n")).collect::<String>()
        ),
    )
    .unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    let id = pin_document(&mut d, &note);
    d.key(KeyCode::Char('h'));
    d.key(KeyCode::PageDown);
    assert_eq!(d.app.pins.state().pins[0].mode, Mode::Anchored);
    assert_eq!(d.app.pins.state().pins[0].scroll, 3);
    fs::write(
        &note,
        format!("Inserted above.\n\n{}", fs::read_to_string(&note).unwrap()),
    )
    .unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.key(KeyCode::Home);
    let pin = &d.app.pins.state().pins[0];
    assert_eq!(pin.scroll, 0);
    assert_eq!(
        grimoire_core::pins::resolve(d.app.pin_body(id).unwrap(), pin.anchor.as_ref()),
        Resolution::Found(2)
    );
    fs::write(&note, "## Plan\nOne\n## Plan\nTwo\n").unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    assert!(d.shows("ANCHOR Ambiguous"));
    let old = d.app.pins.state().clone();
    d.key(KeyCode::PageDown);
    assert_eq!(d.app.pins.state(), &old);
    fs::write(&note, "## Removed\nNew body.\n").unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    assert!(d.shows("ANCHOR Missing"));
    d.key(KeyCode::Char('f'));
    assert!(d.shows("New body."));
}

#[test]
fn wros_pins_quote_capture_uses_original_editor_selection_and_does_not_erase_it() {
    use grimoire_core::documents::Pane;
    use grimoire_core::pins::Anchor;
    let (mut d, note) = secondary_book("pins-quote", 120, 40, true);
    choose_secondary(&mut d, &note);
    d.app.editor.select((4, 0), (4, 9));
    d.draw();
    let selected = d.app.editor.selected_text().unwrap();
    let position = d.app.view_position(Pane::Secondary).unwrap();
    pin_document(&mut d, &note);
    d.key(KeyCode::Char('q'));
    assert_eq!(
        d.app.pins.state().pins[0].anchor,
        Some(Anchor::Quote { text: selected })
    );
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), position);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), position);
}

#[test]
fn wros_pins_known_rename_trash_and_undo_follow_without_source_divergence() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("pins-moves", 120, 40, false);
    let id = pin_document(&mut d, &note);
    d.key(KeyCode::Enter);
    d.app.run_action(palette::Action::Rename);
    d.draw();
    d.typed("Pin source renamed");
    d.key(KeyCode::Enter);
    let renamed = d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()]
        .path
        .clone();
    assert_ne!(renamed, note);
    assert_eq!(d.root.join(&d.app.pins.state().pins[0].source), renamed);
    assert!(d.app.pin_body(id).is_ok());
    d.app.run_action(palette::Action::Delete);
    d.draw();
    d.key(KeyCode::Char('y'));
    assert!(!renamed.exists());
    assert_eq!(d.app.pins.state().pins.len(), 1);
    assert!(d.app.pin_body(id).is_err());
    d.ctrl('z');
    d.app.check_documents_now();
    d.app.check_documents_now();
    assert!(renamed.exists());
    assert!(d.app.pin_body(id).is_ok());
    assert_eq!(d.root.join(&d.app.pins.state().pins[0].source), renamed);
}

#[test]
fn wros_pins_missing_source_keeps_reference_until_explicit_relink() {
    let (mut d, note) = secondary_book("pins-relink", 120, 40, false);
    let id = pin_document(&mut d, &note);
    let original = d.app.pins.state().pins[0].source.clone();
    fs::remove_file(&note).unwrap();
    d.app.refresh_pin_sources();
    d.draw();
    assert!(d.app.pin_body(id).is_err());
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Pins);
    assert_eq!(d.app.pins.state().pins[0].source, original);
    d.key(KeyCode::Char('b'));
    assert!(matches!(d.app.overlay, Overlay::Palette { .. }));
    d.typed("Scene One");
    d.key(KeyCode::Enter);
    assert_eq!(d.app.pins.state().pins[0].id, id);
    assert_ne!(d.app.pins.state().pins[0].source, original);
    assert!(!note.exists());
    assert!(d.app.pin_body(id).unwrap().contains("Primary alpha"));
}

#[test]
fn wros_pins_existing_primary_and_secondary_owners_retain_undo_and_selection() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("pins-owner", 160, 50, false);
    choose_secondary(&mut d, &note);
    d.typed("Owner draft. ");
    d.app.editor.select((0, 0), (0, 5));
    d.draw();
    let secondary = d.app.view_position(Pane::Secondary).unwrap();
    pin_document(&mut d, &note);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), secondary);
    assert_eq!(d.app.focus, Focus::Secondary);
    let primary = first_scene(&d.root);
    pin_document(&mut d, &primary);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.focus, Focus::Editor);
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), secondary);
    d.app.activate_editor(Pane::Secondary);
    d.ctrl('z');
    assert!(!d.app.editor.text().contains("Owner draft."));
}

#[cfg(unix)]
#[test]
fn wros_pins_symlink_and_hardlink_aliases_read_the_unsaved_owner_not_a_stale_node() {
    use grimoire_core::documents::Pane;
    use std::os::unix::fs::symlink;
    let (mut d, _) = secondary_book("pins-aliases", 160, 50, false);
    let primary = first_scene(&d.root);
    let symbolic = d.root.join("notes/pin-symbolic.md");
    let hard = d.root.join("notes/pin-hard.md");
    symlink(&primary, &symbolic).unwrap();
    fs::hard_link(&primary, &hard).unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.app.activate_editor(Pane::Primary);
    d.typed("Unsaved authoritative words. ");
    let position = d.app.view_position(Pane::Primary).unwrap();
    for alias in [symbolic, hard] {
        let id = pin_document(&mut d, &alias);
        assert!(
            d.app
                .pin_body(id)
                .unwrap()
                .contains("Unsaved authoritative words.")
        );
        d.key(KeyCode::Enter);
        assert_eq!(d.app.focus, Focus::Editor);
        assert_eq!(d.app.view_position(Pane::Primary).unwrap(), position);
        assert!(d.app.view_open(Pane::Secondary).is_none());
    }
}

#[cfg(unix)]
#[test]
fn wros_pins_outside_project_symlink_and_internal_recovery_source_are_refused() {
    use std::os::unix::fs::symlink;
    let (mut d, _) = secondary_book("pins-contained", 120, 40, false);
    let outside = Desk::open(book("pins-outside", true), 80, 24);
    let external = first_scene(&outside.root);
    let alias = d.root.join("research/escape.md");
    symlink(&external, &alias).unwrap();
    let original = fs::read(&external).unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.app.run_action(palette::Action::PinDocument(alias));
    assert!(d.app.pins.state().pins.is_empty());
    assert!(d.app.msg.contains("outside"));
    assert_eq!(fs::read(&external).unwrap(), original);
    let internal = d.root.join(".grimoire/recovery/source.md");
    fs::create_dir_all(internal.parent().unwrap()).unwrap();
    fs::write(&internal, "Internal recovery words.").unwrap();
    d.app.run_action(palette::Action::PinDocument(internal));
    assert!(d.app.pins.state().pins.is_empty());
}

#[test]
fn wros_pins_plain_typing_paste_and_editor_undo_shortcuts_cannot_mutate_hidden_source() {
    let (mut d, note) = secondary_book("pins-read-only", 160, 50, false);
    d.key(KeyCode::Tab);
    d.typed("Primary draft. ");
    let primary = d.app.editor.text();
    let id = pin_document(&mut d, &note);
    d.ctrl('z');
    d.ctrl('y');
    d.ctrl('x');
    d.ctrl('v');
    assert_eq!(d.app.editor.text(), primary);
    d.app.editor.select((0, 0), (0, 7));
    let position = d
        .app
        .view_position(grimoire_core::documents::Pane::Primary)
        .unwrap();
    let rect = d.app.rect_editor;
    d.app.on_drag(rect.x + 2, rect.y + 2);
    assert_eq!(
        d.app
            .view_position(grimoire_core::documents::Pane::Primary)
            .unwrap(),
        position
    );
    d.key(KeyCode::Char('g'));
    d.ctrl('z');
    d.ctrl('x');
    d.app.clip = "Safe category".into();
    d.ctrl('v');
    d.key(KeyCode::Enter);
    assert_eq!(d.app.pins.state().pins[0].category, "Safe category");
    assert_eq!(d.app.editor.text(), primary);
    assert_eq!(
        d.app
            .view_position(grimoire_core::documents::Pane::Primary)
            .unwrap(),
        position
    );
    d.key(KeyCode::Esc);
    let rect = d.app.pins.hits[0].1;
    d.app.on_click(rect.x + 1, rect.y + 1);
    d.draw();
    d.app.paste("Cannot insert this.");
    d.ctrl('z');
    d.ctrl('x');
    assert_eq!(d.app.editor.text(), primary);
    assert!(d.app.pin_body(id).unwrap().contains("Secondary beta"));
}

#[test]
fn wros_pins_scopes_follow_primary_context_not_the_secondary_note() {
    use grimoire_core::pins::Scope;
    let (mut d, note) = secondary_book("pins-scope", 160, 50, false);
    let id = pin_document(&mut d, &note);
    assert_eq!(d.app.pin_ids(), vec![id]);
    d.key(KeyCode::Char('s'));
    assert_eq!(d.app.pins.state().pins[0].scope, Scope::Chapter);
    assert_eq!(d.app.pin_ids(), vec![id]);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.focus, Focus::Secondary);
    assert_eq!(d.app.pin_ids(), vec![id]);
    d.app.open_pinboard();
    d.key(KeyCode::Char('s'));
    assert_eq!(d.app.pins.state().pins[0].scope, Scope::Scene);
    assert_eq!(d.app.pin_ids(), vec![id]);
    d.key(KeyCode::Char('s'));
    assert!(d.app.pin_ids().is_empty());
    assert_eq!(d.app.pins.state().pins[0].scope, Scope::Hidden);
    d.key(KeyCode::Char('s'));
    assert_eq!(d.app.pin_ids(), vec![id]);
}

#[test]
fn wros_pins_sidebar_list_scroll_is_distinct_from_per_card_scroll() {
    let (mut d, note) = secondary_book("pins-list-scroll", 160, 24, true);
    for _ in 0..9 {
        pin_document(&mut d, &note);
    }
    d.key(KeyCode::Esc);
    d.draw();
    let rect = d.app.pins.hits[0].1;
    d.app.on_click(rect.x + 1, rect.y + 1);
    d.draw();
    d.key(KeyCode::PageDown);
    let first = d.app.pins.state().selected.unwrap();
    for _ in 0..7 {
        d.key(KeyCode::Down);
    }
    assert!(d.app.pins.state().sidebar_scroll > 0);
    assert_eq!(
        d.app
            .pins
            .state()
            .pins
            .iter()
            .find(|p| p.id == first)
            .unwrap()
            .scroll,
        3
    );
    let last = d.app.pins.state().selected.unwrap();
    assert_ne!(last, first);
    assert_eq!(
        d.app
            .pins
            .state()
            .pins
            .iter()
            .find(|p| p.id == last)
            .unwrap()
            .scroll,
        0
    );
}

#[test]
fn wros_pins_render_uses_cached_body_and_cannot_recreate_deleted_metadata() {
    use grimoire_core::pins::Store;
    let (mut d, note) = secondary_book("pins-cached-render", 120, 40, false);
    let id = pin_document(&mut d, &note);
    let before = d.app.pins.state().clone();
    fs::write(&note, "Disk-only changed words.\n").unwrap();
    let path = Store::path(&d.root);
    fs::remove_file(&path).unwrap();
    d.draw();
    assert!(d.shows("Secondary beta lives here."));
    assert!(!path.exists());
    assert_eq!(d.app.pins.state(), &before);
    assert!(!d.app.pin_body(id).unwrap().contains("Disk-only"));
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    assert!(d.shows("Disk-only changed words."));
    assert!(!path.exists());
}

#[test]
fn wros_pins_source_shrink_is_visible_and_next_scroll_clamps_without_editing_source() {
    let (mut d, note) = secondary_book("pins-shrink", 120, 40, true);
    pin_document(&mut d, &note);
    for _ in 0..10 {
        d.key(KeyCode::PageDown);
    }
    fs::write(&note, "Short source.\n").unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    assert!(d.shows("Source shortened"));
    d.key(KeyCode::PageUp);
    assert_eq!(d.app.pins.state().pins[0].scroll, 0);
    assert!(d.shows("Short source."));
    assert_eq!(fs::read_to_string(&note).unwrap(), "Short source.\n");
}

#[test]
fn wros_pins_failed_manuscript_save_blocks_source_replacement_and_keeps_recovery() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("pins-source-save-fail", 120, 40, false);
    let third = d.root.join("notes/third-pin-source.md");
    fs::write(&third, "Third source original.\n").unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    choose_secondary(&mut d, &note);
    d.typed("Keep unsaved owner. ");
    let owner = d.app.view_open(Pane::Secondary);
    let backup = note.with_extension("kept");
    fs::rename(&note, &backup).unwrap();
    fs::create_dir(&note).unwrap();
    pin_document(&mut d, &third);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.view_open(Pane::Secondary), owner);
    assert!(
        d.app
            .view_editor(Pane::Secondary)
            .unwrap()
            .text()
            .contains("Keep unsaved owner.")
    );
    assert_eq!(
        fs::read_to_string(&third).unwrap(),
        "Third source original.\n"
    );
    let kept = recovery::dir(&d.root).join(note.strip_prefix(&d.root).unwrap());
    assert!(
        fs::read_to_string(&kept)
            .unwrap()
            .contains("Keep unsaved owner.")
    );
    let primary = d.app.view_open(Pane::Primary);
    d.key(KeyCode::Char('e'));
    assert_eq!(d.app.view_open(Pane::Primary), primary);
    assert!(
        fs::read_to_string(&kept)
            .unwrap()
            .contains("Keep unsaved owner.")
    );
    fs::remove_dir(&note).unwrap();
    fs::rename(&backup, &note).unwrap();
    assert!(d.app.commit_saves());
}

#[test]
fn wros_pins_lessons_require_actual_demo_pin_save_and_anchored_scroll_return() {
    use crate::app::wros::Page;
    let root = std::env::temp_dir().join(format!(
        "grimoire-ui-pins-shipped-tutorial-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    grimoire_core::tutorial::create_demo(&root).unwrap();
    let note = root.join("notes/pin-practice.md");
    let original = fs::read(&note).unwrap();
    let mut d = Desk::open(root, 120, 40);
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 11 });
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::Palette { .. }));
    assert!(!d.app.deck.progress.completed.contains(&11));
    d.typed("Pin Practice");
    d.key(KeyCode::Enter);
    assert!(d.app.deck.progress.completed.contains(&11));
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 12 });
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Pins);
    d.key(KeyCode::Home);
    assert!(!d.app.deck.progress.completed.contains(&12));
    d.key(KeyCode::Char('h'));
    d.key(KeyCode::Home);
    assert!(!d.app.deck.progress.completed.contains(&12));
    d.key(KeyCode::PageDown);
    d.key(KeyCode::Home);
    assert!(d.app.deck.progress.completed.contains(&12));
    let progress = grimoire_core::tutorial::Store::load(&d.root)
        .unwrap()
        .progress;
    assert!(progress.completed.contains(&11));
    assert!(progress.completed.contains(&12));
    assert_eq!(fs::read(&note).unwrap(), original);
    assert_eq!(
        d.app.pins.state().pins[0].source,
        PathBuf::from("notes/pin-practice.md")
    );
}

#[test]
fn wros_pins_tutorial_never_uses_a_real_novel_as_an_exercise() {
    use crate::app::wros::Page;
    let (mut d, note) = secondary_book("pins-tutorial-real", 120, 40, true);
    let original = fs::read(&note).unwrap();
    for id in [11, 12] {
        d.app.overlay = Overlay::Deck(Page::Lesson { id });
        d.key(KeyCode::Enter);
        assert!(d.app.deck.note.contains("safe demo"));
        assert!(!d.app.deck.progress.completed.contains(&id));
        assert!(d.app.deck.progress.active.is_none());
    }
    assert!(d.app.pins.state().pins.is_empty());
    assert_eq!(fs::read(&note).unwrap(), original);
}

#[test]
fn wros_pins_custom_alias_opens_board_without_typing_into_prose() {
    use crate::app::wros::Page;
    let (mut d, _) = secondary_book("pins-shortcut", 120, 40, false);
    let original = d.app.editor.text();
    d.app.overlay = Overlay::Deck(Page::Shortcuts {
        sel: 8,
        capture: true,
    });
    d.app.add_deck_shortcut("Ctrl+Alt+P");
    d.app.overlay = Overlay::None;
    d.press(KeyEvent::new(
        KeyCode::Char('p'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(d.app.overlay, Overlay::Pins);
    assert_eq!(d.app.editor.text(), original);
    d.key(KeyCode::F(1));
    assert!(matches!(d.app.overlay, Overlay::Help { .. }));
    assert!(d.shows("Sticky-note pins"));
}

#[test]
fn wros_pins_tab_reveals_the_selected_card_instead_of_focusing_offscreen_content() {
    let (mut d, note) = secondary_book("pins-focus-reveal", 160, 24, true);
    for _ in 0..9 {
        pin_document(&mut d, &note);
    }
    let id = d.app.pins.state().selected.unwrap();
    d.key(KeyCode::Esc);
    assert_eq!(d.app.focus, Focus::Editor);
    d.key(KeyCode::Tab);
    assert_eq!(d.app.focus, Focus::Pins);
    assert!(d.app.pins.hits.iter().any(|(shown, _)| *shown == id));
    d.key(KeyCode::PageDown);
    assert_eq!(
        d.app
            .pins
            .state()
            .pins
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .scroll,
        3
    );
}

#[test]
fn wros_pins_order_skips_archived_cards_and_empty_collection_wheel_is_inert() {
    use grimoire_core::pins::Life;
    let (mut d, note) = secondary_book("pins-filter-order", 120, 40, true);
    let a = pin_document(&mut d, &note);
    let b = pin_document(&mut d, &note);
    let c = pin_document(&mut d, &note);
    d.app
        .pins
        .update(|s| {
            s.set_life(b, Life::Archived)?;
            s.selected = Some(a);
            Ok(())
        })
        .unwrap();
    d.key(KeyCode::Char('J'));
    assert_eq!(
        d.app
            .pins
            .state()
            .pins
            .iter()
            .filter(|p| p.life == Life::Active)
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![c, a]
    );
    d.key(KeyCode::Tab);
    d.key(KeyCode::Char('u'));
    assert_eq!(d.app.pins.board_life, Life::Archived);
    let state = d.app.pins.state().clone();
    let rect = d.app.pins.board_preview.get();
    d.app.on_scroll(rect.x + 1, rect.y + 1, true);
    d.draw();
    assert_eq!(d.app.pins.state(), &state);
}

#[test]
fn wros_pins_external_source_conflict_stays_on_original_while_local_words_are_parked() {
    let (mut d, note) = secondary_book("pins-source-conflict", 120, 40, false);
    let id = pin_document(&mut d, &note);
    d.key(KeyCode::Enter);
    d.app.clip = "Local conflicting source words. ".into();
    d.ctrl('v');
    fs::write(&note, "External source version wins on disk.\n").unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    assert_eq!(
        fs::read_to_string(&note).unwrap(),
        "External source version wins on disk.\n"
    );
    assert!(
        d.app
            .pin_body(id)
            .unwrap()
            .contains("External source version")
    );
    assert!(!d.app.pin_body(id).unwrap().contains("Local conflicting"));
    assert!(
        d.app
            .project
            .nodes
            .iter()
            .any(|n| n.parked && n.body.contains("Local conflicting source words"))
    );
    assert_eq!(d.root.join(&d.app.pins.state().pins[0].source), note);
}

#[test]
fn wros_pins_non_utf8_source_stays_unavailable_without_destroying_its_bytes() {
    let (mut d, note) = secondary_book("pins-source-nonutf8", 120, 40, false);
    let id = pin_document(&mut d, &note);
    let bytes = b"Raw \xff words remain.\n";
    fs::write(&note, bytes).unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.draw();
    assert!(d.app.pin_body(id).is_err());
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Pins);
    assert_eq!(fs::read(&note).unwrap(), bytes);
    assert_eq!(d.app.pins.state().pins.len(), 1);
}

#[test]
fn wros_pins_strict_focus_does_not_focus_a_hidden_secondary_source_owner() {
    use grimoire_core::documents::Pane;
    let (mut d, note) = secondary_book("pins-focus-owner", 160, 50, false);
    choose_secondary(&mut d, &note);
    let selected = d.app.view_position(Pane::Secondary).unwrap();
    pin_document(&mut d, &note);
    d.key(KeyCode::Esc);
    d.ctrl('d');
    assert!(d.app.focus_mode);
    d.app.open_pinboard();
    d.key(KeyCode::Char('e'));
    assert_eq!(d.app.overlay, Overlay::Pins);
    assert_eq!(d.app.focus, Focus::Editor);
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), selected);
    assert!(d.app.msg.contains("strict focus"));
}

#[cfg(unix)]
#[test]
fn wros_pins_ambiguous_retained_editor_ownership_refuses_to_guess_a_body() {
    use grimoire_core::documents::Pane;
    use std::os::unix::fs::symlink;
    let (mut d, note) = secondary_book("pins-ambiguous-owner", 160, 50, false);
    choose_secondary(&mut d, &note);
    d.typed("Unique retained local note. ");
    let id = pin_document(&mut d, &note);
    let primary = first_scene(&d.root);
    let original = fs::read(&primary).unwrap();
    let primary_pos = d.app.view_position(Pane::Primary).unwrap();
    let secondary_pos = d.app.view_position(Pane::Secondary).unwrap();
    fs::remove_file(&note).unwrap();
    symlink(&primary, &note).unwrap();
    d.app.refresh_pin_sources();
    assert!(
        d.app
            .pin_body(id)
            .unwrap_err()
            .contains("two retained editor")
    );
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Pins);
    assert_eq!(d.app.view_position(Pane::Primary).unwrap(), primary_pos);
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), secondary_pos);
    assert_eq!(fs::read(&primary).unwrap(), original);
    let kept = recovery::dir(&d.root).join(note.strip_prefix(&d.root).unwrap());
    assert!(
        fs::read_to_string(kept)
            .unwrap()
            .contains("Unique retained local note.")
    );
}

fn journal_day(d: &Desk) -> grimoire_core::journal::Day {
    grimoire_core::journal::Store::load(&d.root, &d.app.journal.date)
        .unwrap()
        .day()
        .clone()
}
fn journal_path(d: &Desk) -> PathBuf {
    grimoire_core::journal::Store::path(&d.root, &d.app.journal.date).unwrap()
}
fn reflection_path(d: &Desk) -> PathBuf {
    grimoire_core::journal::reflection_path(&d.root, &d.app.journal.date).unwrap()
}
fn journal_manuscript_save(d: &mut Desk, text: &str) {
    d.app.overlay = Overlay::None;
    d.app
        .run_action(palette::Action::Open(first_scene(&d.root)));
    d.app.paste(text);
    d.ctrl('s');
    d.draw();
}

#[test]
fn wros_footnote_switch_updates_bar_progress_and_saved_journal_counts() {
    let (mut d, _) = secondary_book("footnote-days", 120, 40, false);
    journal_manuscript_save(&mut d, "\n\nBody words[^note].\n\n[^note]: Two words.\n\n");
    let day = journal_day(&d);
    assert_eq!(day.facts[0].observation.daily_net(true), Some(5));
    assert_eq!(day.facts[0].observation.daily_net(false), Some(2));
    let native_total = d.app.project.total_words();
    let inclusive = crate::ui::thousands(native_total);
    let exclusive = crate::ui::thousands(native_total - 3);
    let goal = crate::ui::thousands(d.app.project.meta.target_words);
    d.app.msg.clear();
    d.draw();
    assert!(d.shows("today 5"));
    assert!(d.shows(&format!(" {inclusive} / {goal} ")));
    d.app.run_action(palette::Action::Progress);
    d.draw();
    assert!(d.shows(&format!(" {inclusive} of {goal} words")));
    d.key(KeyCode::Esc);

    d.app.run_action(palette::Action::Productivity);
    d.key(KeyCode::Char('f'));
    d.key(KeyCode::Esc);
    d.app.msg.clear();
    d.draw();
    assert!(d.shows("today 2"));
    assert!(d.shows(&format!(" {exclusive} / {goal} ")));
    d.app.run_action(palette::Action::Progress);
    d.draw();
    assert!(d.shows("2 words of the "), "{}", d.screen());
    assert!(d.shows(&format!(" {exclusive} of {goal} words")));
    assert_eq!(d.app.project.total_words(), native_total);
    d.app.run_action(palette::Action::Journal);
    d.draw();
    assert!(d.shows("daily net +2"));
    assert_eq!(journal_day(&d), day);
}

#[test]
fn wros_journal_saved_facts_and_original_reflection_work_at_four_sizes_and_restart() {
    use grimoire_core::documents::Pane;
    use grimoire_core::journal::Kind as FactKind;
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut d, _) = secondary_book(&format!("journal-flow-{w}"), w, h, false);
        let initial = d.app.project.total_words();
        journal_manuscript_save(&mut d, "Measured manuscript words. ");
        let total = d.app.project.total_words();
        let facts = journal_day(&d);
        assert_eq!(facts.facts.len(), 1);
        let o = &facts.facts[0].observation;
        assert_eq!(o.manuscript_words, total as u64);
        assert_eq!(o.initial_manuscript_words, Some(initial as u64));
        assert_eq!(o.delta_since_open(), Some(total as i64 - initial as i64));
        let source = first_scene(&d.root);
        let manuscript = fs::read(&source).unwrap();
        let recorded = fs::read(journal_path(&d)).unwrap();
        d.app.run_action(palette::Action::Journal);
        d.draw();
        assert!(d.shows("Writing journal"));
        d.key(KeyCode::Tab);
        assert!(d.app.journal.reflection);
        let note = reflection_path(&d);
        assert!(!note.exists());
        d.key(KeyCode::Enter);
        assert_eq!(d.app.focus, Focus::Secondary);
        assert_eq!(
            d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()].path,
            note
        );
        d.app.paste("I discovered a quieter ending. ");
        d.ctrl('s');
        assert!(
            fs::read_to_string(&note)
                .unwrap()
                .contains("quieter ending")
        );
        assert_eq!(fs::read(&source).unwrap(), manuscript);
        assert_eq!(fs::read(journal_path(&d)).unwrap(), recorded);
        d.app.run_action(palette::Action::Journal);
        d.key(KeyCode::Tab);
        assert!(d.shows("quieter ending"));
        assert!(d.app.try_quit());
        assert_eq!(
            journal_day(&d).facts.last().unwrap().kind,
            FactKind::ExitRequested
        );
        let final_facts = fs::read(journal_path(&d)).unwrap();
        let note_bytes = fs::read(&note).unwrap();
        let mut restarted = Desk::open(d.root.clone(), w, h);
        restarted.app.run_action(palette::Action::Journal);
        assert_eq!(journal_day(&restarted).facts.len(), 2);
        restarted.key(KeyCode::Tab);
        assert!(
            restarted
                .app
                .journal_body()
                .unwrap()
                .contains("quieter ending")
        );
        assert!(restarted.app.try_quit());
        assert_eq!(fs::read(journal_path(&restarted)).unwrap(), final_facts);
        assert_eq!(fs::read(&note).unwrap(), note_bytes);
    }
}
#[test]
fn wros_journal_view_navigation_and_note_only_saves_never_invent_writing_facts() {
    let (mut d, _) = secondary_book("journal-no-phantoms", 100, 30, false);
    let file = journal_path(&d);
    d.app.run_action(palette::Action::Journal);
    for key in [
        KeyCode::Right,
        KeyCode::Left,
        KeyCode::Char('t'),
        KeyCode::Tab,
        KeyCode::Home,
        KeyCode::Char('r'),
    ] {
        d.key(key);
    }
    assert!(!file.exists());
    d.key(KeyCode::Enter);
    d.app
        .paste("A self-reported reflection, not manuscript writing. ");
    d.ctrl('s');
    assert!(!file.exists());
    assert!(d.app.try_quit());
    assert!(!file.exists());
    assert_eq!(d.app.journal.fact_count(), 0);
}
#[test]
fn wros_journal_negative_net_is_not_gross_deleted_or_active_time() {
    let (mut d, _) = secondary_book("journal-negative", 100, 30, false);
    let total = d.app.project.total_words();
    d.app
        .activate_editor(grimoire_core::documents::Pane::Primary);
    d.ctrl('a');
    d.ctrl('x');
    d.ctrl('s');
    let day = journal_day(&d);
    let o = &day.facts[0].observation;
    assert!(o.delta_since_open().unwrap() < 0);
    assert_eq!(
        o.delta_since_open(),
        Some(d.app.project.total_words() as i64 - total as i64)
    );
    assert!(o.daily_net_words.unwrap() < 0);
    let text = fs::read_to_string(journal_path(&d)).unwrap();
    for invented in ["active_seconds", "gross_words", "deleted_words", "duration"] {
        assert!(!text.contains(invented));
    }
}
#[test]
fn wros_journal_checkpoints_are_throttled_and_exit_request_is_idempotent() {
    let (mut d, _) = secondary_book("journal-throttle", 100, 30, false);
    journal_manuscript_save(&mut d, "First real save. ");
    assert_eq!(journal_day(&d).facts.len(), 1);
    journal_manuscript_save(&mut d, "Another real save. ");
    assert_eq!(journal_day(&d).facts.len(), 1);
    d.app.journal.expire_checkpoint_for_test();
    journal_manuscript_save(&mut d, "After the monotonic interval. ");
    assert_eq!(journal_day(&d).facts.len(), 2);
    assert!(d.app.try_quit());
    let bytes = fs::read(journal_path(&d)).unwrap();
    assert!(d.app.try_quit());
    assert_eq!(fs::read(journal_path(&d)).unwrap(), bytes);
    assert_eq!(journal_day(&d).facts.len(), 3);
}
#[test]
fn wros_journal_existing_source_yaml_undo_and_primary_ownership_are_preserved() {
    use grimoire_core::documents::Pane;
    let (mut d, research) = secondary_book("journal-owner", 160, 50, false);
    let path = reflection_path(&d);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let original = "---\ntitle: My own reflection\ncustom:\n  values: [one, two] # untouched\n---\n\nOriginal reflection.\n";
    fs::write(&path, original).unwrap();
    d.app.reload_for_shots();
    choose_secondary(&mut d, &research);
    d.app.run_action(palette::Action::Open(path.clone()));
    d.app.paste("Unique unsaved reflection. ");
    let body = d.app.editor.text();
    let position = d.app.view_position(Pane::Primary).unwrap();
    let second = d.app.view_position(Pane::Secondary).unwrap();
    d.app.run_action(palette::Action::Journal);
    assert!(d.app.journal_body().unwrap().contains("Unique unsaved"));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.focus, Focus::Editor);
    assert_eq!(d.app.view_position(Pane::Primary).unwrap(), position);
    assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), second);
    assert_eq!(d.app.editor.text(), body);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    d.ctrl('s');
    let (front, _) = project::split_frontmatter(&fs::read_to_string(&path).unwrap());
    let (expected, _) = project::split_frontmatter(original);
    assert_eq!(front, expected);
    d.ctrl('z');
    assert!(!d.app.editor.text().contains("Unique unsaved"));
    d.ctrl('y');
    assert!(d.app.editor.text().contains("Unique unsaved"));
}
#[test]
fn wros_journal_readonly_controls_cut_undo_paste_and_drag_cannot_mutate_hidden_editors() {
    use grimoire_core::documents::Pane;
    let (mut d, _) = secondary_book("journal-readonly", 120, 40, true);
    d.app.activate_editor(Pane::Primary);
    d.app.paste("Do not undo this while reading. ");
    d.app.editor.select((0, 0), (0, 10));
    let body = d.app.editor.text();
    let position = d.app.view_position(Pane::Primary).unwrap();
    d.app.run_action(palette::Action::Journal);
    d.app.clip = "eettrr".into();
    for key in ['z', 'y', 'x', 'a', 'v'] {
        d.ctrl(key);
    }
    d.typed("ZZZZ");
    let r = d.app.rect_editor;
    d.app.on_drag(r.x + 3, r.y + 3);
    assert_eq!(d.app.editor.text(), body);
    assert_eq!(d.app.view_position(Pane::Primary).unwrap(), position);
    assert!(!reflection_path(&d).exists());
    assert_eq!(d.app.overlay, Overlay::Journal);
}
#[test]
fn wros_journal_cached_drawing_performs_no_source_reads_or_metadata_writes() {
    let (mut d, _) = secondary_book("journal-cache", 100, 30, false);
    journal_manuscript_save(&mut d, "Saved. ");
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Enter);
    d.app.paste("Cached reflection survives a missing file. ");
    d.ctrl('s');
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Tab);
    let facts = journal_path(&d);
    let note = reflection_path(&d);
    fs::remove_file(&facts).unwrap();
    fs::remove_file(&note).unwrap();
    for _ in 0..3 {
        d.draw();
        assert!(d.shows("Cached reflection"));
    }
    assert!(!facts.exists());
    assert!(!note.exists());
    d.app.refresh_journal_source();
    assert!(d.app.journal_body().is_err());
}
#[test]
fn wros_journal_fact_and_reflection_reader_scrolls_preserve_both_editor_positions() {
    use grimoire_core::documents::Pane;
    use grimoire_core::journal::{Kind as FactKind, Observation, Store};
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut d, research) = secondary_book(&format!("journal-scroll-{w}"), w, h, true);
        let date = d.app.journal.date.clone();
        let mut store = Store::load(&d.root, &date).unwrap();
        for n in 0..24 {
            let at = chrono::DateTime::parse_from_rfc3339(&format!("{date}T10:{n:02}:00+00:00"))
                .unwrap();
            store
                .append(
                    FactKind::SavedCheckpoint,
                    Observation::new(at, at, Some(10), 10 + n, Some(n as i64), None).unwrap(),
                )
                .unwrap();
        }
        let path = reflection_path(&d);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            (0..80)
                .map(|n| format!("Reflection row {n:02}.\n"))
                .collect::<String>(),
        )
        .unwrap();
        d.app.reload_for_shots();
        choose_secondary(&mut d, &research);
        d.app.editor.select((2, 2), (4, 5));
        let secondary = d.app.view_position(Pane::Secondary).unwrap();
        let primary = d.app.view_position(Pane::Primary).unwrap();
        d.app.run_action(palette::Action::Journal);
        d.key(KeyCode::PageDown);
        assert_eq!(d.app.journal.scroll, 10);
        d.key(KeyCode::Tab);
        assert_eq!(d.app.journal.scroll, 0);
        d.key(KeyCode::PageDown);
        assert_eq!(d.app.journal.scroll, 10);
        assert!(d.shows("Reflection row 10"));
        d.key(KeyCode::End);
        d.key(KeyCode::Home);
        assert_eq!(d.app.view_position(Pane::Primary).unwrap(), primary);
        assert_eq!(d.app.view_position(Pane::Secondary).unwrap(), secondary);
    }
}
#[test]
fn wros_journal_unknown_future_and_corrupt_facts_preserve_bytes_and_block_unrecorded_quit() {
    use grimoire_core::journal::{Day, Store};
    for (tag, text) in [
        ("broken", "{ broken".into()),
        ("future", {
            let mut d = Day::empty(&chrono::Local::now().format("%Y-%m-%d").to_string()).unwrap();
            d.version = 999;
            serde_json::to_string(&d).unwrap()
        }),
        (
            "unknown",
            format!(
                "{{\"version\":1,\"date\":\"{}\",\"next_id\":1,\"facts\":[],\"future\":true}}",
                chrono::Local::now().format("%Y-%m-%d")
            ),
        ),
    ] {
        let root = book(&format!("journal-{tag}"), true);
        let date = chrono::Local::now().format("%Y-%m-%d").to_string();
        let file = Store::path(&root, &date).unwrap();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, &text).unwrap();
        let mut d = Desk::open(root, 100, 30);
        journal_manuscript_save(&mut d, "The manuscript must still save. ");
        assert!(
            fs::read_to_string(first_scene(&d.root))
                .unwrap()
                .contains("manuscript must still save")
        );
        assert_eq!(d.app.journal.pending.len(), 1);
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert!(!d.app.try_quit());
        assert_eq!(d.app.journal.pending.len(), 2);
        d.app.run_action(palette::Action::Journal);
        d.draw();
        assert!(d.shows("Recorded observations unavailable"));
        d.key(KeyCode::Char('r'));
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert_eq!(d.app.journal.fact_count(), 0);
        assert!(!d.app.journal.pending.is_empty());
    }
}
#[test]
fn wros_journal_external_append_requires_explicit_reload_before_merging_pending_facts() {
    use grimoire_core::journal::{Kind as FactKind, Observation, Store};
    let (mut d, _) = secondary_book("journal-external", 100, 30, false);
    let date = d.app.journal.date.clone();
    let mut external = Store::load(&d.root, &date).unwrap();
    let at = chrono::Local::now().fixed_offset();
    external
        .append(
            FactKind::SavedCheckpoint,
            Observation::new(at, at, Some(13), 17, Some(4), None).unwrap(),
        )
        .unwrap();
    let bytes = fs::read(journal_path(&d)).unwrap();
    journal_manuscript_save(&mut d, "Own saved checkpoint. ");
    assert_eq!(d.app.journal.pending.len(), 1);
    assert_eq!(fs::read(journal_path(&d)).unwrap(), bytes);
    d.app.run_action(palette::Action::Journal);
    assert_eq!(d.app.journal.fact_count(), 1);
    assert_eq!(d.app.journal.pending.len(), 1);
    d.key(KeyCode::Char('r'));
    assert!(d.app.journal.pending.is_empty());
    let day = journal_day(&d);
    assert_eq!(day.facts.len(), 2);
    assert_eq!(day.facts[0], external.day().facts[0]);
    assert!(d.app.try_quit());
    assert_eq!(journal_day(&d).facts.len(), 3);
}
#[test]
fn wros_journal_io_failure_keeps_pending_observation_until_explicit_retry() {
    let (mut d, _) = secondary_book("journal-io", 100, 30, false);
    let file = journal_path(&d);
    fs::create_dir_all(&file).unwrap();
    journal_manuscript_save(&mut d, "Save prose despite journal failure. ");
    assert_eq!(d.app.journal.pending.len(), 1);
    assert_eq!(d.app.journal.fact_count(), 0);
    let source = fs::read(first_scene(&d.root)).unwrap();
    fs::remove_dir(&file).unwrap();
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Char('r'));
    assert!(d.app.journal.pending.is_empty());
    assert_eq!(journal_day(&d).facts.len(), 1);
    assert_eq!(fs::read(first_scene(&d.root)).unwrap(), source);
}
#[test]
fn wros_journal_waiting_source_save_cannot_create_reflection_or_record_clean_facts_or_quit() {
    let (mut d, _) = secondary_book("journal-waiting", 100, 30, false);
    d.app
        .activate_editor(grimoire_core::documents::Pane::Primary);
    d.app.paste("Keep these unsaved manuscript words. ");
    let file = first_scene(&d.root);
    let backup = file.with_extension("kept");
    fs::rename(&file, &backup).unwrap();
    fs::create_dir(&file).unwrap();
    d.ctrl('s');
    assert!(d.app.project.dirty_count() > 0);
    assert!(!journal_path(&d).exists());
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Journal);
    assert!(!reflection_path(&d).exists());
    assert!(!d.app.try_quit());
    assert!(d.app.editor.text().contains("unsaved manuscript"));
    let copy = recovery::dir(&d.root).join(file.strip_prefix(&d.root).unwrap());
    assert!(
        fs::read_to_string(copy)
            .unwrap()
            .contains("unsaved manuscript")
    );
    fs::remove_dir(&file).unwrap();
    fs::rename(&backup, &file).unwrap();
}
#[cfg(unix)]
#[test]
fn wros_journal_reflection_outside_and_manuscript_aliases_are_not_used_as_manual_sources() {
    use std::os::unix::fs::symlink;
    let (mut d, _) = secondary_book("journal-source-containment", 100, 30, false);
    let file = reflection_path(&d);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let outside = d
        .root
        .parent()
        .unwrap()
        .join(format!("wd-journal-outside-{}", std::process::id()));
    fs::write(&outside, "Outside text must not be displayed or changed.").unwrap();
    symlink(&outside, &file).unwrap();
    d.app.reload_for_shots();
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Tab);
    assert!(d.app.journal_body().is_err());
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Journal);
    assert_eq!(
        fs::read_to_string(&outside).unwrap(),
        "Outside text must not be displayed or changed."
    );
    fs::remove_file(&file).unwrap();
    let manuscript = first_scene(&d.root);
    let bytes = fs::read(&manuscript).unwrap();
    symlink(&manuscript, &file).unwrap();
    d.app.refresh_journal_source();
    assert!(d.app.journal_body().unwrap_err().contains("manuscript"));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Journal);
    assert_eq!(fs::read(&manuscript).unwrap(), bytes);
    fs::remove_file(outside).unwrap();
}
#[cfg(unix)]
#[test]
fn wros_journal_non_utf8_reflection_is_unavailable_and_never_replaced() {
    let (mut d, _) = secondary_book("journal-nonutf8", 100, 30, false);
    let file = reflection_path(&d);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let bytes = b"\xff\xfe original bytes";
    fs::write(&file, bytes).unwrap();
    d.app.reload_for_shots();
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Tab);
    assert!(d.app.journal_body().is_err());
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Journal);
    assert_eq!(fs::read(file).unwrap(), bytes);
}
#[test]
fn wros_journal_strict_focus_cannot_create_or_focus_a_hidden_secondary_reflection() {
    use grimoire_core::documents::Pane;
    let (mut d, _) = secondary_book("journal-strict", 120, 40, false);
    d.app.activate_editor(Pane::Primary);
    d.ctrl('d');
    assert!(d.app.focus_mode);
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Enter);
    assert!(!reflection_path(&d).exists());
    assert_eq!(d.app.overlay, Overlay::Journal);
    d.key(KeyCode::Esc);
    d.ctrl('d');
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.focus, Focus::Secondary);
    d.app.activate_editor(Pane::Primary);
    d.ctrl('d');
    let primary = d.app.view_position(Pane::Primary).unwrap();
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Char('e'));
    assert_eq!(d.app.overlay, Overlay::Journal);
    assert_eq!(d.app.view_position(Pane::Primary).unwrap(), primary);
    assert_eq!(d.app.views.active, Pane::Primary);
}
#[test]
fn wros_journal_tutorial_requires_recorded_facts_review_and_actual_saved_reflection() {
    use crate::app::wros::Page;
    let root = std::env::temp_dir().join(format!(
        "grimoire-ui-journal-shipped-demo-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    grimoire_core::tutorial::create_demo(&root).unwrap();
    let mut d = Desk::open(root, 120, 40);
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 14 });
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Journal);
    assert!(!d.app.deck.progress.completed.contains(&14));
    d.key(KeyCode::Tab);
    d.key(KeyCode::Enter);
    d.app
        .paste("Reflection without a reviewed recorded checkpoint. ");
    d.ctrl('s');
    assert!(!d.app.deck.progress.completed.contains(&14));
    let first = d
        .app
        .project
        .nodes
        .iter()
        .find(|n| n.in_manuscript && n.kind == project::Kind::Scene)
        .unwrap()
        .path
        .clone();
    d.app.run_action(palette::Action::Open(first));
    d.app.paste("Real manuscript work in the safe demo. ");
    d.ctrl('s');
    d.app.run_action(palette::Action::Journal);
    assert!(!d.app.journal.day.facts.is_empty());
    d.key(KeyCode::Tab);
    d.key(KeyCode::Enter);
    assert!(!d.app.deck.progress.completed.contains(&14));
    d.app.paste("I reflected after seeing the saved facts. ");
    assert!(!d.app.deck.progress.completed.contains(&14));
    d.ctrl('s');
    assert!(d.app.deck.progress.completed.contains(&14));
    assert!(
        grimoire_core::tutorial::Store::load(&d.root)
            .unwrap()
            .progress
            .completed
            .contains(&14)
    );
}
#[test]
fn wros_journal_lesson_never_uses_an_ordinary_novel_for_its_exercise() {
    use crate::app::wros::Page;
    let (mut d, _) = secondary_book("journal-real-novel", 100, 30, false);
    let before = fs::read(first_scene(&d.root)).unwrap();
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 14 });
    d.key(KeyCode::Enter);
    assert!(d.app.deck.note.contains("safe demo"));
    assert!(d.app.deck.progress.active.is_none());
    assert!(!journal_path(&d).exists());
    assert!(!reflection_path(&d).exists());
    assert_eq!(fs::read(first_scene(&d.root)).unwrap(), before);
}
#[test]
fn wros_journal_alias_help_and_menu_open_the_same_reader() {
    use crate::app::wros::Page;
    let mut d = Desk::open(book("journal-alias", true), 120, 40);
    let before = d.app.editor.text();
    d.app.overlay = Overlay::Deck(Page::Shortcuts {
        sel: 11,
        capture: true,
    });
    d.app.add_deck_shortcut("Ctrl+Alt+J");
    d.app.overlay = Overlay::None;
    d.press(KeyEvent::new(
        KeyCode::Char('j'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(d.app.overlay, Overlay::Journal);
    assert_eq!(d.app.editor.text(), before);
    d.key(KeyCode::F(1));
    assert!(matches!(d.app.overlay, Overlay::Help { .. }));
    assert!(d.shows("Writing journal"));
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    d.menu(&["Tools", "Notes", "Writing journal"]);
    assert_eq!(d.app.overlay, Overlay::Journal);
}
#[test]
fn wros_journal_selected_date_controls_only_its_own_reflection_source() {
    let (mut d, _) = secondary_book("journal-date", 100, 30, false);
    let today = d.app.journal.date.clone();
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Left);
    let previous = d.app.journal.date.clone();
    assert_ne!(previous, today);
    d.key(KeyCode::Enter);
    d.app.paste("A reflection for yesterday. ");
    d.ctrl('s');
    let old = grimoire_core::journal::reflection_path(&d.root, &previous).unwrap();
    assert!(fs::read_to_string(old).unwrap().contains("for yesterday"));
    assert!(
        !grimoire_core::journal::reflection_path(&d.root, &today)
            .unwrap()
            .exists()
    );
    assert!(!journal_path(&d).exists());
    d.app.run_action(palette::Action::Journal);
    assert_eq!(d.app.journal.date, today);
    d.key(KeyCode::Tab);
    assert!(d.app.journal_body().is_err());
}
#[test]
fn wros_journal_book_switch_resets_observation_baseline_and_never_leaks_other_reflections() {
    let (mut d, _) = secondary_book("journal-book-a", 100, 30, false);
    journal_manuscript_save(&mut d, "A book private writing. ");
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Enter);
    d.app.paste("Private reflection in book A. ");
    d.ctrl('s');
    let other = Desk::open(book("journal-book-b", true), 100, 30);
    let initial = other.app.project.total_words();
    assert!(d.app.open_book(&other.root));
    assert_eq!(d.app.journal.fact_count(), 0);
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Tab);
    assert!(
        !d.app
            .journal_body()
            .is_ok_and(|b| b.contains("Private reflection"))
    );
    d.app.overlay = Overlay::None;
    let first = first_scene(&other.root);
    d.app.run_action(palette::Action::Open(first));
    d.app.paste("Different book words. ");
    d.ctrl('s');
    let day = grimoire_core::journal::Store::load(&other.root, &d.app.journal.date).unwrap();
    assert_eq!(
        day.day().facts[0].observation.initial_manuscript_words,
        Some(initial as u64)
    );
}
#[cfg(unix)]
#[test]
fn wros_journal_sources_and_book_switch_work_through_a_symlinked_root() {
    use grimoire_core::documents::Pane;
    use std::os::unix::fs::symlink;
    let root = book("journal-root-alias", true);
    let aliases = book("journal-root-alias-links", false);
    let alias = aliases.join("linked-book");
    symlink(&root, &alias).unwrap();
    let mut d = Desk::open(alias.clone(), 100, 30);
    let reflection =
        grimoire_core::journal::ensure_reflection(&alias, &d.app.journal.date).unwrap();
    assert_ne!(reflection, reflection_path(&d));
    d.app.reload_for_shots();
    d.app.run_action(palette::Action::Open(reflection.clone()));
    assert_eq!(
        d.app.project.nodes[d.app.open.unwrap()].path,
        reflection_path(&d)
    );
    assert_eq!(d.app.views.active, Pane::Primary);
    d.app
        .paste("Original reflection through a canonical helper path. ");
    d.ctrl('s');
    assert!(
        fs::read_to_string(reflection)
            .unwrap()
            .contains("Original reflection")
    );

    let other = another_book("journal-switch-alias");
    let other_alias = aliases.join("linked-other");
    symlink(&other, &other_alias).unwrap();
    assert!(d.app.open_book(&other_alias));
    let initial = d.app.project.total_words();
    d.app
        .run_action(palette::Action::Open(first_scene(&other_alias)));
    d.app.paste("A genuinely saved manuscript observation. ");
    d.ctrl('s');
    let day = grimoire_core::journal::Store::load(&other_alias, &d.app.journal.date).unwrap();
    assert_eq!(day.day().facts.len(), 1);
    assert_eq!(
        day.day().facts[0].observation.initial_manuscript_words,
        Some(initial as u64)
    );

    let before = d.app.editor.text();
    d.app.run_action(palette::Action::Open(first_scene(&alias)));
    assert_eq!(d.app.editor.text(), before);
    assert!(d.app.msg.contains("not loaded in this project"));
}
#[cfg(unix)]
#[test]
fn wros_journal_ambiguous_retained_editor_aliases_refuse_to_guess_and_rescue_both_bodies() {
    use grimoire_core::documents::Pane;
    use std::os::unix::fs::symlink;
    let (mut d, research) = secondary_book("journal-ambiguous", 160, 50, false);
    let note = grimoire_core::journal::ensure_reflection(&d.root, &d.app.journal.date).unwrap();
    d.app.reload_for_shots();
    choose_secondary(&mut d, &research);
    d.app.run_action(palette::Action::Open(note.clone()));
    d.app.paste("Unique unsaved reflection context. ");
    d.app.activate_editor(Pane::Secondary);
    d.app.paste("Unique unsaved research context. ");
    let original = fs::read(&note).unwrap();
    fs::remove_file(&research).unwrap();
    symlink(&note, &research).unwrap();
    d.app.run_action(palette::Action::Journal);
    assert!(d.app.journal_body().unwrap_err().contains("two retained"));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Journal);
    assert_eq!(fs::read(&note).unwrap(), original);
    // The helper may return a canonical root while Project retains the
    // original spelling. Recovery copies use the loaded node's relative path.
    let reflection = reflection_path(&d);
    for (path, words) in [
        (&reflection, "unsaved reflection"),
        (&research, "unsaved research"),
    ] {
        let copy = recovery::dir(&d.root).join(path.strip_prefix(&d.root).unwrap());
        assert!(fs::read_to_string(copy).unwrap().contains(words));
    }
}

#[test]
fn wros_journal_explicit_snapshot_requires_real_saved_work_and_never_duplicates_unchanged_counts() {
    let (mut d, _) = secondary_book("journal-explicit", 100, 30, false);
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Char('c'));
    assert!(!journal_path(&d).exists());
    journal_manuscript_save(&mut d, "First checkpoint. ");
    journal_manuscript_save(&mut d, "Updated saved project counts. ");
    assert_eq!(journal_day(&d).facts.len(), 1);
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Char('c'));
    assert_eq!(journal_day(&d).facts.len(), 2);
    d.key(KeyCode::Char('c'));
    assert_eq!(journal_day(&d).facts.len(), 2);
    d.key(KeyCode::Esc);
    d.app.paste("Not saved yet. ");
    d.app.run_action(palette::Action::Journal);
    d.key(KeyCode::Char('c'));
    assert_eq!(journal_day(&d).facts.len(), 2);
    assert!(d.app.msg.contains("Save both"));
}

#[test]
fn wros_journal_unreadable_manuscript_totals_do_not_become_invented_complete_counts() {
    let root = book("journal-incomplete", true);
    let source = first_scene(&root);
    let unknown = source.with_file_name("02-Unreadable.md");
    fs::write(&unknown, b"\xff\xfe must not become zero words").unwrap();
    let mut d = Desk::open(root, 100, 30);
    assert!(
        d.app
            .project
            .nodes
            .iter()
            .any(|n| n.in_manuscript && n.read_only)
    );
    journal_manuscript_save(&mut d, "Known source writing still saves. ");
    assert!(
        fs::read_to_string(&source)
            .unwrap()
            .contains("Known source writing")
    );
    assert!(!journal_path(&d).exists());
    assert!(d.app.journal.warning.contains("total unavailable"));
    assert!(!d.app.try_quit());
    assert!(d.app.journal.pending.is_empty());
    d.app.overlay = Overlay::Journal;
    d.app.msg = "Ctrl-Q again to quit anyway · Journal exit observation unavailable".into();
    d.draw();
    assert!(d.shows("Q again to quit anyway"));
    d.app.overlay = Overlay::None;
    assert!(!journal_path(&d).exists());
    assert_eq!(
        fs::read(&unknown).unwrap(),
        b"\xff\xfe must not become zero words"
    );
    fs::write(&unknown, "Repaired external source.\n").unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    journal_manuscript_save(&mut d, "After repair. ");
    let day = journal_day(&d);
    assert_eq!(day.facts.len(), 1);
    let o = &day.facts[0].observation;
    assert_eq!(o.manuscript_words, d.app.project.total_words() as u64);
    assert!(o.initial_manuscript_words.is_none());
    assert!(o.delta_since_open().is_none());
    assert!(o.daily_net_words.is_none());
}

// ---- M4: source-preserving scratchpad, handoff and explicit pane starters ----
fn workflow_note(d: &mut Desk, body: &str) -> (u64, PathBuf) {
    d.app.run_action(palette::Action::Scratchpad);
    d.key(KeyCode::Char('n'));
    assert_eq!(d.app.overlay, Overlay::None, "{}", d.app.msg);
    assert_eq!(d.app.focus, Focus::Secondary);
    let id = d.app.workflow.selected.unwrap();
    let path = d.root.join(grimoire_core::workflow::scratch_path(id));
    d.app.paste(body);
    d.ctrl('s');
    assert!(fs::read_to_string(&path).unwrap().contains(body));
    (id, path)
}
fn workflow_link(d: &mut Desk, id: u64) {
    let scene = first_scene(&d.root);
    d.app.link_scratchpad(id, &scene);
    assert_eq!(
        d.app
            .workflow
            .state()
            .unwrap()
            .note(id)
            .unwrap()
            .scene
            .as_deref(),
        Some(scene.strip_prefix(&d.root).unwrap())
    );
}
fn workflow_intention(d: &mut Desk, body: &str) {
    d.app.run_action(palette::Action::Handoff);
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::None, "{}", d.app.msg);
    d.app.paste(body);
    d.ctrl('s');
    d.app.run_action(palette::Action::Handoff);
    d.key(KeyCode::Char('s'));
    assert!(
        d.app.workflow.state().unwrap().handoff.show_on_open,
        "{}",
        d.app.msg
    );
    assert!(d.app.workflow.state().unwrap().handoff.intention.is_some());
}
#[test]
fn wros_workflow_four_size_multi_note_scene_link_and_original_preserving_promotion() {
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut d, _) = secondary_book(&format!("workflow-sizes-{width}"), width, height, false);
        let manuscript = fs::read(first_scene(&d.root)).unwrap();
        let before = d.app.project.total_words();
        let (id, source) = workflow_note(&mut d, "Original scene-linked scratch idea. ");
        assert_eq!(d.app.project.total_words(), before);
        assert!(!journal_path(&d).exists());
        let original = fs::read(&source).unwrap();
        workflow_link(&mut d, id);
        d.key(KeyCode::Char('p'));
        let target = d.root.join(grimoire_core::workflow::promotion_path(id));
        assert!(target.is_file(), "{}", d.app.msg);
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(fs::read(first_scene(&d.root)).unwrap(), manuscript);
        assert!(d.app.project.total_words() > before);
        assert!(!journal_path(&d).exists());
        let promoted = fs::read(&target).unwrap();
        d.key(KeyCode::Char('p'));
        assert_eq!(fs::read(&target).unwrap(), promoted);
        let (other, other_path) = workflow_note(&mut d, "Separate second note. ");
        assert_ne!(id, other);
        assert_ne!(source, other_path);
        assert_eq!(fs::read(&source).unwrap(), original);
        assert_eq!(d.app.workflow.state().unwrap().notes.len(), 2);
        assert!(d.app.try_quit());
        let root = d.root.clone();
        let mut restarted = Desk::open(root, width, height);
        restarted.app.run_action(palette::Action::Scratchpad);
        assert_eq!(restarted.app.workflow.state().unwrap().notes.len(), 2);
        restarted.app.workflow.selected = Some(id);
        restarted.key(KeyCode::Enter);
        restarted.app.paste("Loaded original after restart. ");
        restarted.ctrl('s');
        assert!(
            fs::read_to_string(&source)
                .unwrap()
                .contains("Loaded original after restart")
        );
        assert_eq!(fs::read(target).unwrap(), promoted);
    }
}
#[test]
fn wros_workflow_existing_owner_raw_yaml_and_undo_remain_original() {
    use grimoire_core::documents::Pane;
    let (mut d, _) = secondary_book("workflow-owner", 120, 40, false);
    let (id, path) = workflow_note(&mut d, "First original. ");
    d.app.paste("Second original edit. ");
    d.ctrl('s');
    let edited = fs::read(&path).unwrap();
    d.app.run_action(palette::Action::Scratchpad);
    d.key(KeyCode::Char('e'));
    assert_eq!(d.app.views.active, Pane::Secondary);
    assert_eq!(fs::read(&path).unwrap(), edited);
    d.ctrl('z');
    d.ctrl('s');
    assert!(
        !fs::read_to_string(&path)
            .unwrap()
            .contains("Second original edit")
    );
    d.ctrl('y');
    d.ctrl('s');
    assert_eq!(fs::read(&path).unwrap(), edited);
    d.app.run_action(palette::Action::Scratchpad);
    workflow_link(&mut d, id);
    d.key(KeyCode::Char('p'));
    d.key(KeyCode::Char('v'));
    assert_eq!(d.app.views.active, Pane::Primary);
    assert_eq!(
        d.app.project.nodes[d.app.open.unwrap()].path,
        d.root.join(grimoire_core::workflow::promotion_path(id))
    );
    assert_eq!(fs::read(path).unwrap(), edited);
}
#[test]
fn wros_workflow_reader_scroll_cut_and_undo_never_follow_or_mutate_either_editor() {
    use grimoire_core::documents::Pane;
    let (mut d, _) = secondary_book("workflow-reader", 100, 30, true);
    let (_, path) = workflow_note(
        &mut d,
        &(0..70)
            .map(|i| format!("Original scratch paragraph {i}.\n"))
            .collect::<String>(),
    );
    let source = fs::read(&path).unwrap();
    let a = d.app.view_position(Pane::Primary);
    let b = d.app.view_position(Pane::Secondary);
    d.app.run_action(palette::Action::Scratchpad);
    d.key(KeyCode::End);
    assert!(d.app.workflow.scroll > 0);
    d.ctrl('z');
    d.ctrl('x');
    d.ctrl('v');
    assert_eq!(d.app.view_position(Pane::Primary), a);
    assert_eq!(d.app.view_position(Pane::Secondary), b);
    assert_eq!(fs::read(path).unwrap(), source);
    d.key(KeyCode::Home);
    assert_eq!(d.app.workflow.scroll, 0);
}
#[test]
fn wros_workflow_render_is_cache_only_even_when_originals_and_index_disappear() {
    let (mut d, _) = secondary_book("workflow-cache", 100, 30, false);
    let (_, path) = workflow_note(&mut d, "Cached original marker. ");
    d.app.run_action(palette::Action::Scratchpad);
    fs::remove_file(path).unwrap();
    let meta = grimoire_core::workflow::Store::path(&d.root);
    let raw = fs::read(&meta).unwrap();
    fs::remove_file(&meta).unwrap();
    d.draw();
    assert!(d.shows("Cached original marker"));
    assert!(!meta.exists());
    fs::write(meta, raw).unwrap();
}
#[test]
fn wros_workflow_missing_original_is_not_recreated_or_promoted() {
    let (mut d, _) = secondary_book("workflow-missing", 100, 30, false);
    let (id, path) = workflow_note(&mut d, "Keep missing source words. ");
    workflow_link(&mut d, id);
    d.app.overlay = Overlay::None;
    d.app
        .activate_editor(grimoire_core::documents::Pane::Primary);
    d.app.hide_secondary();
    fs::remove_file(&path).unwrap();
    d.app.run_action(palette::Action::Scratchpad);
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('p'));
    assert!(!path.exists());
    assert!(
        !d.root
            .join(grimoire_core::workflow::promotion_path(id))
            .exists()
    );
}
#[test]
fn wros_workflow_archive_trash_and_restore_never_delete_original_notes() {
    let (mut d, _) = secondary_book("workflow-life", 100, 30, false);
    let (id, path) = workflow_note(&mut d, "Keep original throughout lifecycle. ");
    let raw = fs::read(&path).unwrap();
    d.app.run_action(palette::Action::Scratchpad);
    d.key(KeyCode::Char('a'));
    assert_eq!(
        d.app.workflow.state().unwrap().note(id).unwrap().life,
        grimoire_core::pins::Life::Archived
    );
    d.key(KeyCode::Tab);
    d.key(KeyCode::Delete);
    assert_eq!(
        d.app.workflow.state().unwrap().note(id).unwrap().life,
        grimoire_core::pins::Life::Trashed
    );
    d.key(KeyCode::Tab);
    d.key(KeyCode::Char('a'));
    assert_eq!(
        d.app.workflow.state().unwrap().note(id).unwrap().life,
        grimoire_core::pins::Life::Active
    );
    assert_eq!(fs::read(path).unwrap(), raw);
}
#[test]
fn wros_workflow_metadata_conflict_and_index_io_failure_roll_back_before_copying() {
    let (mut d, _) = secondary_book("workflow-conflict", 100, 30, false);
    let (id, path) = workflow_note(&mut d, "Do not overwrite in promotion. ");
    workflow_link(&mut d, id);
    let original = fs::read(&path).unwrap();
    let meta = grimoire_core::workflow::Store::path(&d.root);
    let valid = fs::read(&meta).unwrap();
    fs::write(&meta, "External incompatible workflow").unwrap();
    d.key(KeyCode::Char('p'));
    assert!(
        !d.root
            .join(grimoire_core::workflow::promotion_path(id))
            .exists()
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(
        fs::read_to_string(&meta).unwrap(),
        "External incompatible workflow"
    );
    fs::write(&meta, valid).unwrap();
    d.key(KeyCode::Char('r'));
    fs::remove_file(&meta).unwrap();
    fs::create_dir(&meta).unwrap();
    d.key(KeyCode::Char('p'));
    assert!(
        !d.root
            .join(grimoire_core::workflow::promotion_path(id))
            .exists()
    );
    assert_eq!(fs::read(&path).unwrap(), original);
}
#[test]
fn wros_workflow_unknown_future_state_never_creates_scratch_sources_or_rewrites_metadata() {
    for raw in [
        "bad",
        "{\"version\":999}",
        "{\"version\":1,\"future\":true}",
    ] {
        let root = book(&format!("workflow-invalid-{}", raw.len()), true);
        let meta = grimoire_core::workflow::Store::path(&root);
        fs::create_dir_all(meta.parent().unwrap()).unwrap();
        fs::write(&meta, raw).unwrap();
        let mut d = Desk::open(root, 80, 24);
        d.app.run_action(palette::Action::Scratchpad);
        d.draw();
        assert!(d.shows("Workflow metadata unavailable"));
        d.key(KeyCode::Char('n'));
        assert_eq!(fs::read_to_string(&meta).unwrap(), raw);
        assert!(!d.root.join("notes/scratchpad").exists());
        assert_eq!(d.app.overlay, Overlay::Scratchpad);
    }
}
#[test]
fn wros_workflow_waiting_dirty_source_blocks_new_note_handoff_and_starter_without_lost_buffers() {
    let (mut d, _) = secondary_book("workflow-waiting", 100, 30, false);
    d.app
        .activate_editor(grimoire_core::documents::Pane::Primary);
    d.app.paste("Unsaved protected primary words. ");
    let path = first_scene(&d.root);
    let backup = path.with_extension("backup");
    fs::rename(&path, &backup).unwrap();
    fs::create_dir(&path).unwrap();
    d.app.run_action(palette::Action::Scratchpad);
    d.key(KeyCode::Char('n'));
    assert!(!d.root.join("notes/scratchpad").exists());
    assert!(d.app.editor.text().contains("Unsaved protected"));
    d.app.run_action(palette::Action::Handoff);
    d.key(KeyCode::Enter);
    assert!(!d.root.join("notes/handoff.md").exists());
    d.app
        .apply_starter_preset(1, grimoire_core::workspaces::Preset::Planning);
    assert!(!d.root.join("notes/workspaces/planning.md").exists());
    assert!(d.app.project.dirty_count() > 0);
    assert!(d.app.editor.text().contains("Unsaved protected"));
    let copy = recovery::dir(&d.root).join(path.strip_prefix(&d.root).unwrap());
    assert!(
        fs::read_to_string(copy)
            .unwrap()
            .contains("Unsaved protected")
    );
    fs::remove_dir(&path).unwrap();
    fs::rename(backup, path).unwrap();
}
#[test]
fn wros_workflow_strict_focus_cannot_create_or_focus_hidden_secondary() {
    let (mut d, _) = secondary_book("workflow-strict", 100, 30, false);
    let (_, source) = workflow_note(&mut d, "Owned secondary note. ");
    d.app
        .activate_editor(grimoire_core::documents::Pane::Primary);
    d.ctrl('d');
    assert!(d.app.focus_mode);
    d.app.run_action(palette::Action::Scratchpad);
    let count = d.app.workflow.state().unwrap().notes.len();
    d.key(KeyCode::Char('n'));
    assert_eq!(d.app.workflow.state().unwrap().notes.len(), count);
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('e'));
    assert_eq!(d.app.overlay, Overlay::Scratchpad);
    d.app.run_action(palette::Action::Handoff);
    d.key(KeyCode::Enter);
    assert!(!d.root.join("notes/handoff.md").exists());
    d.key(KeyCode::Char('e'));
    assert_eq!(d.app.overlay, Overlay::None);
    assert_eq!(
        fs::read_to_string(source)
            .unwrap()
            .matches("Owned secondary")
            .count(),
        1
    );
}
#[cfg(unix)]
#[test]
fn wros_workflow_external_alias_collision_refuses_to_guess_and_rescues_both_original_contexts() {
    use std::os::unix::fs::symlink;
    let (mut d, research) = secondary_book("workflow-aliases", 120, 40, false);
    let (_, note) = workflow_note(&mut d, "Original note source. ");
    d.app.paste("Unsaved note context. ");
    d.app.run_action(palette::Action::Open(research.clone()));
    d.app.paste("Unsaved research context. ");
    let raw = fs::read(&note).unwrap();
    fs::remove_file(&research).unwrap();
    symlink(&note, &research).unwrap();
    d.app.run_action(palette::Action::Scratchpad);
    assert!(
        d.app
            .scratch_body(d.app.workflow.selected.unwrap())
            .is_err()
    );
    d.key(KeyCode::Enter);
    assert_eq!(d.app.overlay, Overlay::Scratchpad);
    assert_eq!(fs::read(&note).unwrap(), raw);
    for (path, text) in [(&note, "Unsaved note"), (&research, "Unsaved research")] {
        let copy = recovery::dir(&d.root).join(path.strip_prefix(&d.root).unwrap());
        assert!(fs::read_to_string(copy).unwrap().contains(text));
    }
}
#[test]
fn wros_workflow_non_utf8_original_cannot_be_promoted_or_replaced() {
    let (mut d, _) = secondary_book("workflow-utf8", 100, 30, false);
    let (id, path) = workflow_note(&mut d, "Before external bytes. ");
    workflow_link(&mut d, id);
    d.app.hide_secondary();
    fs::write(&path, b"\xff\xfe external source").unwrap();
    d.app.check_documents_now();
    d.app.check_documents_now();
    d.app.run_action(palette::Action::Scratchpad);
    assert!(d.app.scratch_body(id).is_err());
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('p'));
    assert_eq!(fs::read(path).unwrap(), b"\xff\xfe external source");
    assert!(
        !d.root
            .join(grimoire_core::workflow::promotion_path(id))
            .exists()
    );
}
#[test]
fn wros_workflow_handoff_four_size_actual_original_reopen_and_context_resume() {
    use grimoire_core::documents::Pane;
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut d, _) = secondary_book(&format!("handoff-sizes-{width}"), width, height, true);
        d.app.editor.place(13, 4);
        d.app.editor.scroll = 7;
        let manuscript = fs::read(first_scene(&d.root)).unwrap();
        workflow_intention(&mut d, "Tomorrow, follow the original river scene. ");
        let path = d.root.join("notes/handoff.md");
        let original = fs::read(&path).unwrap();
        assert!(!journal_path(&d).exists());
        assert!(d.app.try_quit());
        let root = d.root.clone();
        let mut reopened = Desk::open(root, width, height);
        assert_eq!(reopened.app.overlay, Overlay::Handoff);
        assert!(reopened.shows("Tomorrow, follow the original river scene"));
        reopened.key(KeyCode::Enter);
        reopened.app.paste("Real loaded handoff edit. ");
        reopened.ctrl('s');
        assert!(
            fs::read_to_string(&path)
                .unwrap()
                .contains("Real loaded handoff")
        );
        reopened.ctrl('z');
        reopened.ctrl('s');
        assert_eq!(fs::read(&path).unwrap(), original);
        reopened.app.run_action(palette::Action::Handoff);
        reopened.key(KeyCode::Char('g'));
        assert_eq!(reopened.app.overlay, Overlay::None);
        assert_eq!(reopened.app.views.active, Pane::Primary);
        assert_eq!(reopened.app.editor.cy, 13);
        assert_eq!(reopened.app.editor.cx, 4);
        assert_eq!(fs::read(first_scene(&reopened.root)).unwrap(), manuscript);
    }
}
#[test]
fn wros_workflow_handoff_requires_nonempty_prose_and_supports_no_manuscript_context() {
    let (mut d, research) = secondary_book("handoff-no-context", 100, 30, false);
    d.app.run_action(palette::Action::Handoff);
    d.key(KeyCode::Char('s'));
    assert!(d.app.workflow.state().unwrap().handoff.intention.is_none());
    d.app.run_action(palette::Action::Open(research));
    workflow_intention(&mut d, "Work on a note next time. ");
    assert!(
        d.app
            .workflow
            .state()
            .unwrap()
            .handoff
            .intention
            .as_ref()
            .unwrap()
            .position
            .is_none()
    );
    let original = fs::read(d.root.join("notes/handoff.md")).unwrap();
    d.key(KeyCode::Char('o'));
    assert!(!d.app.workflow.state().unwrap().handoff.show_on_open);
    let root = d.root.clone();
    let reopened = Desk::open(root, 100, 30);
    assert_ne!(reopened.app.overlay, Overlay::Handoff);
    assert_eq!(
        fs::read(reopened.root.join("notes/handoff.md")).unwrap(),
        original
    );
}
#[test]
fn wros_workflow_handoff_does_not_override_source_recovery_priority() {
    let (mut d, _) = secondary_book("handoff-recovery", 100, 30, false);
    workflow_intention(&mut d, "Recover first, intention later. ");
    let primary = first_scene(&d.root);
    let saved = fs::read_to_string(&primary).unwrap();
    recovery::keep(
        &d.root,
        &primary,
        &format!("{saved}\nRecovered unsaved original.\n"),
    )
    .unwrap();
    let root = d.root.clone();
    let reopened = Desk::open(root, 100, 30);
    assert!(matches!(reopened.app.overlay, Overlay::Recover { .. }));
}
#[test]
fn wros_workflow_handoff_missing_source_is_reported_not_recreated_on_startup() {
    let (mut d, _) = secondary_book("handoff-missing", 100, 30, false);
    workflow_intention(&mut d, "This original may move externally. ");
    let path = d.root.join("notes/handoff.md");
    d.app.hide_secondary();
    fs::remove_file(&path).unwrap();
    let root = d.root.clone();
    let reopened = Desk::open(root, 100, 30);
    assert_eq!(reopened.app.overlay, Overlay::Handoff);
    assert!(!path.exists());
    assert!(reopened.app.handoff_body().is_err());
}
#[test]
fn wros_workflow_book_switch_separates_all_original_notes_and_handoff_metadata() {
    let (mut d, _) = secondary_book("workflow-first", 100, 30, false);
    workflow_note(&mut d, "Private first-book scratch. ");
    workflow_intention(&mut d, "Private first-book intention. ");
    let other = Desk::open(book("workflow-second", true), 100, 30);
    assert!(d.app.open_book(&other.root));
    assert!(d.app.workflow.state().unwrap().notes.is_empty());
    assert!(d.app.workflow.state().unwrap().handoff.intention.is_none());
    d.app.run_action(palette::Action::Handoff);
    assert!(
        !d.app
            .handoff_body()
            .is_ok_and(|b| b.contains("Private first-book"))
    );
}
#[test]
fn wros_workflow_lessons_require_real_promotion_and_handoff_reopen_in_safe_demo() {
    use crate::app::wros::Page;
    let root = std::env::temp_dir().join(format!("wd-workflow-tutorial-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    grimoire_core::tutorial::create_demo(&root).unwrap();
    let mut d = Desk::open(root, 120, 40);
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 15 });
    d.key(KeyCode::Enter);
    assert!(!d.app.deck.progress.completed.contains(&15));
    d.key(KeyCode::Char('n'));
    d.app.paste("Actual safe-demo idea. ");
    d.ctrl('s');
    d.app.run_action(palette::Action::Scratchpad);
    d.key(KeyCode::Char('p'));
    assert!(!d.app.deck.progress.completed.contains(&15));
    let id = d.app.workflow.selected.unwrap();
    let scene = d
        .app
        .project
        .nodes
        .iter()
        .find(|n| n.in_manuscript && n.kind == project::Kind::Scene)
        .unwrap()
        .path
        .clone();
    d.app.link_scratchpad(id, &scene);
    d.key(KeyCode::Char('p'));
    assert!(d.app.deck.progress.completed.contains(&15));
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 16 });
    d.key(KeyCode::Enter);
    assert!(!d.app.deck.progress.completed.contains(&16));
    workflow_intention(&mut d, "An original next-open intention in the demo. ");
    assert!(!d.app.deck.progress.completed.contains(&16));
    assert!(d.app.try_quit());
    let root = d.root.clone();
    let reopened = Desk::open(root, 120, 40);
    assert_eq!(reopened.app.overlay, Overlay::Handoff);
    assert!(reopened.app.deck.progress.completed.contains(&16));
    assert!(
        grimoire_core::tutorial::Store::load(&reopened.root)
            .unwrap()
            .progress
            .completed
            .contains(&16)
    );
}
#[test]
fn wros_workflow_lessons_never_launch_writing_exercises_on_an_ordinary_novel() {
    use crate::app::wros::Page;
    let (mut d, _) = secondary_book("workflow-real", 100, 30, false);
    let before = fs::read(first_scene(&d.root)).unwrap();
    for id in [15, 16] {
        d.app.overlay = Overlay::Deck(Page::Lesson { id });
        d.key(KeyCode::Enter);
        assert!(d.app.deck.note.contains("safe demo"));
        assert!(d.app.deck.progress.active.is_none());
    }
    assert_eq!(fs::read(first_scene(&d.root)).unwrap(), before);
    assert!(!d.root.join("notes/scratchpad").exists());
    assert!(!d.root.join("notes/handoff.md").exists());
}
#[test]
fn wros_workflow_starters_populate_real_original_panes_without_replacing_existing_prose() {
    use grimoire_core::{documents::Pane, workspaces::Preset};
    for (width, height) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let (mut d, _) = secondary_book(&format!("workflow-starters-{width}"), width, height, true);
        let primary = fs::read(first_scene(&d.root)).unwrap();
        for (slot, preset) in Preset::ALL.into_iter().enumerate() {
            d.app.apply_starter_preset(slot, preset);
            assert_eq!(d.app.overlay, Overlay::None, "{}", d.app.deck.note);
            assert_eq!(d.app.deck.state.selected, slot);
            if let Some((path, _)) = preset.source() {
                assert_eq!(
                    d.app.project.nodes[d.app.view_open(Pane::Secondary).unwrap()].path,
                    d.root.join(path)
                );
                d.app.activate_editor(Pane::Secondary);
                d.app.paste("Keep this original preset note. ");
                d.ctrl('s');
                let saved = fs::read(d.root.join(path)).unwrap();
                d.app.apply_starter_preset(slot, preset);
                assert_eq!(fs::read(d.root.join(path)).unwrap(), saved);
            } else {
                assert!(d.app.focus_mode);
                assert!(!d.app.views.secondary_visible);
                assert!(d.app.view_open(Pane::Secondary).is_some());
            }
            assert_eq!(fs::read(first_scene(&d.root)).unwrap(), primary);
        }
    }
}
#[test]
fn wros_workflow_starter_refuses_unknown_or_concurrently_changed_layout_before_creating_sources() {
    use grimoire_core::workspaces::{Preset, Store};
    let (mut d, _) = secondary_book("workflow-preset-conflict", 100, 30, false);
    let path = Store::path(&d.root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "Future external layout").unwrap();
    d.app.apply_starter_preset(1, Preset::Planning);
    assert!(!d.root.join("notes/workspaces/planning.md").exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), "Future external layout");
    let mut reopened = Desk::open(d.root.clone(), 100, 30);
    reopened.app.apply_starter_preset(2, Preset::Research);
    assert!(!reopened.root.join("research/workspace.md").exists());
    assert_eq!(fs::read_to_string(path).unwrap(), "Future external layout");
}
#[test]
fn wros_workflow_workspace_pin_sets_filter_without_changing_global_card_lifecycle() {
    use grimoire_core::pins::Scope;
    let (mut d, research) = secondary_book("workflow-pinsets", 100, 30, false);
    d.app.pin_document(&first_scene(&d.root), None);
    let first = d.app.pins.state().pins[0].id;
    d.app.pin_document(&research, None);
    let second = d.app.pins.state().pins[1].id;
    assert_eq!(d.app.pin_count(), 2);
    d.app.save_workspace_pin_set(0, Some(vec![first])).unwrap();
    d.app.save_workspace_pin_set(1, Some(vec![second])).unwrap();
    assert_eq!(d.app.pin_ids(), vec![first]);
    d.app.deck.state.selected = 1;
    assert_eq!(d.app.pin_ids(), vec![second]);
    assert_eq!(d.app.pins.state().pins.len(), 2);
    assert!(
        d.app
            .pins
            .state()
            .pins
            .iter()
            .all(|p| p.scope == Scope::Novel && p.life == grimoire_core::pins::Life::Active)
    );
    d.app.save_workspace_pin_set(1, None).unwrap();
    assert_eq!(d.app.pin_count(), 2);
    let persisted = grimoire_core::workspaces::Store::load(&d.root).unwrap();
    assert_eq!(persisted.state.workspaces[0].pin_ids, Some(vec![first]));
    assert!(persisted.state.workspaces[1].pin_ids.is_none());
    d.app.save_workspace_pin_set(1, Some(vec![second])).unwrap();
    d.app.overlay = Overlay::None;
    d.app.focus = Focus::Pins;
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.nodes[d.app.open.unwrap()].path, research);
}
#[test]
fn wros_workflow_workspace_pin_picker_cancel_and_save_are_explicit() {
    use crate::app::wros::Page;
    let (mut d, _) = secondary_book("workflow-pin-picker", 80, 24, false);
    d.app.pin_document(&first_scene(&d.root), None);
    d.app.overlay = Overlay::Deck(Page::Workspaces { sel: 0 });
    d.key(KeyCode::Char('p'));
    d.key(KeyCode::Char('z'));
    d.key(KeyCode::Esc);
    assert!(d.app.deck.state.current().pin_ids.is_none());
    d.key(KeyCode::Char('p'));
    d.key(KeyCode::Char('z'));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.deck.state.current().pin_ids, Some(vec![]));
    assert_eq!(d.app.pin_count(), 0);
    d.key(KeyCode::Char('p'));
    d.key(KeyCode::Char('A'));
    assert!(d.app.deck.state.current().pin_ids.is_none());
    assert_eq!(d.app.pin_count(), 1);
}

#[test]
fn wros_workflow_command_palette_remains_reachable_from_read_only_readers() {
    let (mut d, _) = secondary_book("workflow-modal-palette", 80, 24, false);
    let before = fs::read(first_scene(&d.root)).unwrap();
    for overlay in [
        Overlay::Pins,
        Overlay::Journal,
        Overlay::Scratchpad,
        Overlay::Handoff,
    ] {
        d.app.overlay = overlay;
        d.ctrl('k');
        assert!(matches!(d.app.overlay, Overlay::Palette { .. }));
        d.key(KeyCode::Esc);
    }
    assert_eq!(fs::read(first_scene(&d.root)).unwrap(), before);
    assert!(d.app.workflow.state().unwrap().notes.is_empty());
}

// ---- real M5 operation ledger, goals, calendars, sprints and challenges ----
#[derive(Clone)]
struct MetricClock(std::sync::Arc<std::sync::Mutex<grimoire_core::accounting::Moment>>);
impl grimoire_core::accounting::Clock for MetricClock {
    fn now(&self) -> grimoire_core::accounting::Moment {
        self.0.lock().unwrap().clone()
    }
}
fn metric_clock(d: &mut Desk) -> MetricClock {
    let clock = MetricClock(std::sync::Arc::new(std::sync::Mutex::new(
        grimoire_core::accounting::Moment {
            mono_ms: 0,
            wall: chrono::DateTime::parse_from_rfc3339("2026-10-25T12:00:00+00:00").unwrap(),
            zone: Some("UTC".into()),
        },
    )));
    d.app.productivity.clock = Box::new(clock.clone());
    d.app.refresh_productivity_snapshot();
    clock
}
fn metric_advance(clock: &MetricClock, ms: u64) {
    let mut t = clock.0.lock().unwrap();
    t.mono_ms += ms;
    t.wall += chrono::Duration::milliseconds(ms as i64);
}
fn metric_totals(
    d: &Desk,
    role: grimoire_core::accounting::Role,
) -> grimoire_core::accounting::Totals {
    grimoire_core::accounting::Totals::collect(
        d.app.productivity.ledger.known.iter(),
        "0001-01-01",
        "9999-12-31",
        role,
    )
}
fn metric_writer(tag: &str, w: u16, h: u16) -> Desk {
    let mut d = Desk::open(book(tag, true), w, h);
    d.app.overlay = Overlay::None;
    d.app.focus = d.app.editor_focus();
    d.app.editor.scene_end();
    d
}

const PROGRESS_DIALOGS: [(&str, palette::Action, crate::app::productivity::Page); 6] = {
    use crate::app::productivity::Page;
    use crate::palette::Action;
    [
        ("Goals…", Action::MeasuredGoals, Page::Goals),
        ("Calendar…", Action::Calendar, Page::Calendar),
        ("Sprints…", Action::AdvancedSprints, Page::Sprints),
        ("Edits…", Action::Productivity, Page::Overview),
        ("Collection…", Action::Achievements, Page::Achievements),
        ("Challenges…", Action::DailyChallenges, Page::Challenges),
    ]
};

#[test]
fn each_progress_dialog_opens_alone_from_tools_progress() {
    let mut d = metric_writer("progress-menu", 80, 24);
    metric_clock(&mut d);
    let entries = palette::entries(&d.app);
    for (label, action, expected) in PROGRESS_DIALOGS {
        d.menu(&["Tools", "Progress", label]);
        assert!(matches!(
            d.app.overlay,
            Overlay::Productivity { page, .. } if page == expected
        ));
        assert_eq!(entries.iter().filter(|e| e.action == action).count(), 1);
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);
    }
}

#[test]
fn no_progress_dialog_draws_the_tab_row() {
    let mut d = metric_writer("progress-no-tabs", 80, 24);
    metric_clock(&mut d);
    for (label, action, expected) in PROGRESS_DIALOGS {
        d.app.run_action(action);
        d.draw();
        assert!(!d.shows("1 edits"), "{label}");
        assert!(!d.shows("Tab page"), "{label}");
        for key in [KeyCode::Tab, KeyCode::BackTab]
            .into_iter()
            .chain(('1'..='6').map(KeyCode::Char))
        {
            d.key(key);
            assert!(
                matches!(d.app.overlay, Overlay::Productivity { page, .. } if page == expected),
                "{label} after {key:?}"
            );
        }
        d.key(KeyCode::Esc);
    }
}

#[test]
fn progress_dialogs_fit_80x24_and_the_hp_stream_grid() {
    for (w, h) in [(80, 24), (124, 38), (136, 42)] {
        let mut d = metric_writer(&format!("progress-fit-{w}"), w, h);
        metric_clock(&mut d);
        for (label, action, _) in PROGRESS_DIALOGS {
            d.app.run_action(action);
            d.draw();
            let title = label.trim_end_matches('…');
            assert!(d.shows(&format!("┌ {title} ")), "{label} at {w}x{h}");
            assert!(d.shows("PgUp/PgDn scroll"), "{label} at {w}x{h}");
            let (x, y) = ((w - 76) / 2, (h - 22) / 2);
            let buf = d.term.backend().buffer();
            assert_eq!(buf[(x, y)].symbol(), "┌");
            assert_eq!(buf[(x + 75, y)].symbol(), "┐");
            assert_eq!(buf[(x, y + 21)].symbol(), "└");
            assert_eq!(buf[(x + 75, y + 21)].symbol(), "┘");
            d.key(KeyCode::Esc);
        }
    }
}

fn metric_value(d: &Desk, metric: grimoire_core::productivity::Metric) -> Option<i128> {
    d.app.productivity.snapshot.lifetime(metric, None, false)
}
fn metric_field(d: &mut Desk, text: &str) {
    let old = match &d.app.overlay {
        Overlay::ProductivityInput { buf, .. } => buf.len(),
        _ => panic!("expected target/date input"),
    };
    for _ in 0..old {
        d.key(KeyCode::Backspace);
    }
    d.typed(text);
    d.key(KeyCode::Enter);
}
fn metric_new_sprint(d: &mut Desk, index: usize, target: &str) {
    d.app.run_action(palette::Action::AdvancedSprints);
    d.key(KeyCode::Char('n'));
    for _ in 0..index {
        d.key(KeyCode::Down);
    }
    d.key(KeyCode::Enter);
    metric_field(d, target);
    assert!(d.app.productivity.sprint.is_some(), "{}", d.app.msg);
}

#[test]
fn wros_productivity_keyboard_paste_undo_are_actual_source_operations_not_net_baselines() {
    use grimoire_core::accounting::Role;
    let mut d = metric_writer("metrics-origins", 100, 30);
    metric_clock(&mut d);
    d.typed("alpha beta ");
    d.app.paste("gamma delta ");
    d.ctrl('z');
    d.ctrl('s');
    let t = metric_totals(&d, Role::Manuscript);
    assert_eq!(
        (
            t.typed.added,
            t.pasted.added,
            t.replay.removed,
            t.net(false)
        ),
        (2, 2, 2, 2)
    );
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    for part in fs::read_dir(d.root.join(".grimoire/writingdeck/ledger/2026-10-25")).unwrap() {
        let text = fs::read_to_string(part.unwrap().path()).unwrap();
        assert!(
            !text.contains("alpha")
                && !text.contains("beta")
                && !text.contains("gamma")
                && !text.contains("delta"),
            "metadata must not copy source prose"
        );
    }
    d.app.run_action(palette::Action::Productivity);
    d.draw();
    assert!(d.shows("┌ Edits "));
    assert!(
        d.shows("Keyboard-pair")
            || d.app
                .productivity
                .rows
                .iter()
                .any(|r| r.contains("NOT a claim of proven exclusive"))
    );
}
#[test]
fn wros_productivity_includes_footnote_words_by_default_and_remembers_opt_out() {
    let mut d = metric_writer("metrics-footnote-default", 120, 40);
    metric_clock(&mut d);
    d.typed("Body ");
    d.app.paste("\n\n[^note]: First second ");
    d.typed("third ");
    d.app.paste("undone ");
    d.ctrl('z');
    d.ctrl('s');

    d.app.run_action(palette::Action::Productivity);
    d.draw();
    assert!(d.shows("footnotes included"));
    assert!(d.shows("Manuscript: input +5 / −0 · net 4"));
    assert!(d.shows("keyboard +2 · paste +3 · undo/redo/restore net -1 · footnotes +4 / −0"));
    assert!(d.app.productivity.summary.ends_with("+5 / −0 · net 4"));

    d.app.run_action(palette::Action::MeasuredGoals);
    d.key(KeyCode::Char('n'));
    d.key(KeyCode::Enter);
    metric_field(&mut d, "10");
    assert!(d.shows("5 / 10"));

    d.app.run_action(palette::Action::Productivity);
    d.key(KeyCode::Char('f'));
    assert!(d.shows("footnotes separate"));
    assert!(d.shows("Manuscript: input +1 / −0 · net 1"));
    assert!(d.shows("keyboard +1 · paste +0 · undo/redo/restore net 0 · footnotes +4 / −0"));
    assert!(d.app.productivity.summary.ends_with("+1 / −0 · net 1"));
    d.app.run_action(palette::Action::MeasuredGoals);
    d.draw();
    assert!(d.shows("1 / 10"));
    assert!(
        !crate::app::productivity::Productivity::load(&d.root)
            .config
            .include_footnotes
    );
}

#[test]
fn wros_productivity_both_editor_sources_are_attributed_and_hidden_notes_never_become_manuscript_words()
 {
    use grimoire_core::accounting::Role;
    let (mut d, note) = secondary_book("metrics-two-panes", 120, 40, false);
    metric_clock(&mut d);
    d.app.focus = d.app.editor_focus();
    d.app.editor.scene_end();
    d.typed(" primaryAdded ");
    choose_secondary(&mut d, &note);
    d.app.editor.scene_end();
    d.typed(" sideAdded ");
    d.app.hide_secondary();
    d.ctrl('s');
    assert_eq!(metric_totals(&d, Role::Manuscript).typed.added, 1);
    assert_eq!(metric_totals(&d, Role::Research).typed.added, 1);
    assert!(fs::read_to_string(note).unwrap().contains("sideAdded"));
    let entries = &d.app.productivity.ledger.known;
    assert!(
        entries
            .iter()
            .any(|e| e.source.path.starts_with("research"))
    );
    assert!(
        entries
            .iter()
            .any(|e| e.source.path.starts_with("manuscript"))
    );
}
#[test]
fn wros_productivity_formatting_find_and_book_undo_do_not_reauthor_untouched_words() {
    use grimoire_core::accounting::Role;
    let mut d = metric_writer("metrics-replace", 120, 40);
    metric_clock(&mut d);
    d.app.paste("cat unchanged other words cat");
    d.ctrl('s');
    d.app.editor.place(0, 1);
    d.ctrl('b');
    d.ctrl('s');
    let t = metric_totals(&d, Role::Manuscript);
    assert_eq!(t.input.added, 5, "format markers cannot add existing words");
    d.app.overlay = Overlay::None;
    d.app.open_find_book("cat".into());
    if let Overlay::FindBook { with, .. } = &mut d.app.overlay {
        *with = Some("dog".into());
    }
    d.app.replace_all_key();
    d.app.on_overlay_key(app::Key::Char('y'));
    d.app.save();
    let t = metric_totals(&d, Role::Manuscript);
    assert_eq!((t.input.added, t.input.removed), (7, 2));
    d.app.overlay = Overlay::None;
    d.ctrl('z');
    d.ctrl('s');
    let t = metric_totals(&d, Role::Manuscript);
    assert_eq!(t.replay.net(false), 0);
    assert_eq!((t.replay.added, t.replay.removed), (2, 2));
    assert_eq!(t.input.gaps + t.replay.gaps, 0);
}
#[test]
fn wros_productivity_idle_cutoff_pause_and_revision_mode_use_injected_monotonic_events() {
    use grimoire_core::accounting::Role;
    let mut d = metric_writer("metrics-clock", 100, 30);
    let clock = metric_clock(&mut d);
    d.typed("a");
    metric_advance(&clock, 500);
    d.typed("b");
    metric_advance(&clock, 61000);
    d.typed("c");
    d.ctrl('s');
    assert_eq!(metric_totals(&d, Role::Manuscript).active_ms, 500);
    d.app.run_action(palette::Action::Productivity);
    d.key(KeyCode::Char('m'));
    assert_eq!(
        d.app.productivity.config.mode,
        grimoire_core::accounting::Mode::Revision
    );
    d.key(KeyCode::Esc);
    metric_advance(&clock, 1000);
    d.typed("d");
    d.ctrl('s');
    assert_eq!(metric_totals(&d, Role::Manuscript).revision_operations, 1);
    assert_eq!(metric_totals(&d, Role::Manuscript).active_ms, 500);
}
#[test]
fn calendar_grid_marks_rest_days_and_today() {
    use grimoire_core::productivity::Schedule;

    let mut d = metric_writer("calendar-grid-marks", 80, 24);
    let clock = metric_clock(&mut d);
    metric_advance(&clock, 8 * 86_400_000); // Monday, November 2
    d.app
        .productivity
        .update(|s| {
            let mut schedule = Schedule::november(2026)?;
            schedule.toggle_rest("2026-11-01")?;
            s.schedule = Some(schedule);
            Ok(())
        })
        .unwrap();
    d.menu(&["Tools", "Progress", "Calendar…"]);

    let rows = d.rows();
    let weekdays = rows
        .iter()
        .position(|row| row.contains(" Mon  Tue  Wed  Thu  Fri  Sat  Sun"))
        .unwrap();
    assert!(rows[weekdays - 1].contains("November 2026"));
    assert!(rows[weekdays + 1].contains(" 1 R"));
    assert!(rows[weekdays + 2].contains("│  2*"));
    assert!(rows[weekdays + 6].contains("│ 30"));
    assert!(
        rows[weekdays + 7..]
            .iter()
            .any(|row| row.contains("2026-11-01 → 2026-11-30 · target 50000"))
    );
}

#[test]
fn calendar_grid_dims_outside_the_schedule_and_crosses_years() {
    use grimoire_core::productivity::Schedule;

    let mut d = metric_writer("calendar-grid-year-end", 80, 24);
    let clock = metric_clock(&mut d);
    metric_advance(&clock, 67 * 86_400_000); // Thursday, December 31
    d.app
        .productivity
        .update(|s| {
            s.schedule = Some(Schedule {
                start: "2026-12-31".into(),
                end: "2027-01-01".into(),
                target: 500,
                rest_days: Default::default(),
            });
            Ok(())
        })
        .unwrap();
    d.menu(&["Tools", "Progress", "Calendar…"]);
    assert!(d.shows("December 2026"));
    d.key(KeyCode::Left);

    // December's final week starts on Monday the 28th. Check Wednesday and Thursday.
    let y = d
        .rows()
        .iter()
        .position(|row| row.contains("│ 28   29   30   31*"))
        .unwrap() as u16;
    let x = (80 - 76) / 2 + 1;
    let buf = d.term.backend().buffer();
    assert!(
        buf[(x + 11, y)]
            .modifier
            .contains(Modifier::DIM | Modifier::REVERSED)
    );
    assert!(!buf[(x + 16, y)].modifier.contains(Modifier::DIM));

    let path = d.root.join(".grimoire/writingdeck/productivity.json");
    let before = fs::read(&path).unwrap();
    d.key(KeyCode::Enter);
    assert!(d.shows("rest day outside schedule"));
    assert_eq!(fs::read(path).unwrap(), before);

    d.key(KeyCode::Char(']'));
    assert!(d.shows("January 2027"));
    d.key(KeyCode::Char('['));
    assert!(d.shows("December 2026"));
    d.keys(&[KeyCode::Home, KeyCode::Right]);
    assert!(d.shows("January 2027"));
    assert!(d.shows("2027-01-01 Fri work"));
    d.key(KeyCode::Home);
    assert!(d.shows("December 2026"));
    assert!(d.shows("2026-12-31 Thu work"));
}

#[test]
fn enter_toggles_a_rest_day_and_saves() {
    use crate::app::productivity::Productivity;

    let mut d = metric_writer("calendar-grid-save", 80, 24);
    metric_clock(&mut d);
    d.menu(&["Tools", "Progress", "Calendar…"]);
    d.keys(&[
        KeyCode::Char('n'),
        KeyCode::Down,
        KeyCode::Down,
        KeyCode::Up,
        KeyCode::Right,
        KeyCode::Enter,
    ]);
    let saved = Productivity::load(&d.root).config.schedule.unwrap();
    assert_eq!(saved.rest_days.len(), 1);
    assert!(saved.rest_days.contains("2026-11-09"));
    assert!(d.shows("2026-11-09 Mon rest"));

    d.key(KeyCode::Enter);
    let saved = Productivity::load(&d.root).config.schedule.unwrap();
    assert!(saved.rest_days.is_empty());
    assert!(d.shows("2026-11-09 Mon work"));
}

#[test]
fn the_bottom_bar_says_rest_day_on_a_rest_day() {
    use grimoire_core::productivity::Schedule;

    let mut d = metric_writer("status-rest-day", 80, 24);
    let clock = metric_clock(&mut d);
    metric_advance(&clock, 8 * 86_400_000); // November 2
    d.app.tick_today_at("2026-11-02".into());
    d.app
        .productivity
        .update(|s| {
            s.schedule = Some(Schedule::november(2026)?);
            Ok(())
        })
        .unwrap();
    d.draw();
    assert!(d.status().contains("today 0"));

    d.menu(&["Tools", "Progress", "Calendar…"]);
    d.keys(&[KeyCode::Enter, KeyCode::Esc]);
    let status = d.status();
    assert!(status.contains("rest day"), "{status}");
    assert!(!status.contains("today 0"), "{status}");

    d.ctrl('d');
    assert!(d.app.focus_mode);
    // Focus mode shows only the page (the owner, rc30): no rest day, no counts.
    assert!(!d.status().contains("rest day"), "{}", d.status());
    d.ctrl('d');
    d.menu(&["Tools", "Progress", "Calendar…"]);
    d.keys(&[KeyCode::Enter, KeyCode::Esc]);
    assert!(d.status().contains("today 0"));
    assert!(!d.status().contains("rest day"));
}

#[test]
fn todays_challenge_is_said_once_a_day() {
    use grimoire_core::challenges;

    let mut d = metric_writer("status-daily-challenge", 80, 24);
    let clock = metric_clock(&mut d);
    let assign = |d: &mut Desk| {
        d.app.run_action(palette::Action::DailyChallenges);
        let day = d.app.productivity.day.take().unwrap().value;
        let exercise = challenges::exercise(&day.assignments[0].record_id).unwrap();
        d.key(KeyCode::Esc);
        format!("Today's challenge: {}", exercise.title)
    };

    let message = assign(&mut d);
    d.app.tick_today_at("2026-10-25".into());
    d.draw();
    assert_eq!(d.app.msg, message);
    assert!(d.status().contains(&message));

    d.app.msg = "saved".into();
    d.app.tick_today_at("2026-10-25".into());
    assert_eq!(d.app.msg, "saved");

    metric_advance(&clock, 86_400_000);
    let message = assign(&mut d);
    d.app.tick_today_at("2026-10-26".into());
    d.draw();
    assert_eq!(d.app.msg, message);
    assert!(d.status().contains(&message));

    d.app.tick_today_at("2026-10-27".into());
    assert!(d.app.msg.is_empty());
    assert!(
        !d.root
            .join(challenges::path("2026-10-27").unwrap())
            .exists()
    );
}

#[test]
fn wros_productivity_calendar_goal_and_all_six_pages_are_real_at_four_sizes() {
    use crate::app::productivity::Page;
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let mut d = metric_writer(&format!("metrics-pages-{w}"), w, h);
        metric_clock(&mut d);
        let before = d.app.editor.text();
        d.ctrl('k');
        d.typed("calendar and rest days");
        d.key(KeyCode::Enter);
        assert!(matches!(
            d.app.overlay,
            Overlay::Productivity {
                page: Page::Calendar,
                ..
            }
        ));
        d.key(KeyCode::Char('n'));
        assert_eq!(
            d.app.productivity.config.schedule.as_ref().unwrap().target,
            50000
        );
        d.key(KeyCode::Char(' '));
        assert!(
            d.app
                .productivity
                .config
                .schedule
                .as_ref()
                .unwrap()
                .rest_days
                .contains("2026-11-01")
        );
        assert!(d.shows("Calendar"));
        d.key(KeyCode::Esc);
        d.menu(&["Tools", "Progress", "Goals…"]);
        d.key(KeyCode::Char('n'));
        d.key(KeyCode::Enter);
        metric_field(&mut d, "25");
        assert_eq!(d.app.productivity.config.goals[0].target, 25);
        d.key(KeyCode::Esc);
        for (label, _, _) in PROGRESS_DIALOGS {
            d.menu(&["Tools", "Progress", label]);
            assert!(matches!(d.app.overlay, Overlay::Productivity { .. }));
            assert!(!d.rows().iter().all(|r| r.trim().is_empty()));
            d.key(KeyCode::Esc);
        }
        assert_eq!(d.app.editor.text(), before);
        assert!(d.app.try_quit());
        let reopened = Desk::open(d.root.clone(), w, h);
        assert_eq!(reopened.app.productivity.config.goals[0].target, 25);
        assert!(
            reopened
                .app
                .productivity
                .config
                .schedule
                .as_ref()
                .unwrap()
                .rest_days
                .contains("2026-11-01")
        );
    }
}
#[test]
fn wros_productivity_calendar_replacement_keeps_prior_rest_day_configuration() {
    let mut d = metric_writer("metrics-cal-history", 100, 30);
    metric_clock(&mut d);
    d.app.run_action(palette::Action::Calendar);
    d.key(KeyCode::Char('n'));
    d.key(KeyCode::Char(' '));
    d.key(KeyCode::Char('n'));
    assert_eq!(d.app.productivity.config.schedule_history.len(), 1);
    assert!(
        d.app.productivity.config.schedule_history[0]
            .rest_days
            .contains("2026-11-01")
    );
    assert!(
        d.app
            .productivity
            .config
            .schedule
            .as_ref()
            .unwrap()
            .rest_days
            .is_empty()
    );
}
#[test]
fn wros_productivity_invalid_target_or_date_keeps_original_settings_and_field() {
    let mut d = metric_writer("metrics-bad-input", 100, 30);
    metric_clock(&mut d);
    d.app.run_action(palette::Action::Calendar);
    d.key(KeyCode::Char('n'));
    let old = fs::read(d.root.join(".grimoire/writingdeck/productivity.json")).unwrap();
    d.key(KeyCode::Char('e'));
    metric_field(&mut d, "2026-02-30");
    assert!(matches!(d.app.overlay, Overlay::ProductivityInput { .. }));
    assert_eq!(
        fs::read(d.root.join(".grimoire/writingdeck/productivity.json")).unwrap(),
        old
    );
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    d.menu(&["Tools", "Progress", "Goals…"]);
    d.key(KeyCode::Char('n'));
    d.key(KeyCode::Enter);
    metric_field(&mut d, "0");
    assert!(d.app.productivity.config.goals.is_empty());
    assert!(matches!(d.app.overlay, Overlay::ProductivityInput { .. }));
}
#[test]
fn wros_productivity_measured_daily_completion_needs_accepted_subsequent_manuscript_work() {
    check_measured_daily_completion(true);
    check_measured_daily_completion(false);
}

fn check_measured_daily_completion(milestones: bool) {
    use grimoire_core::challenges::{Evidence, Status};
    let mut d = metric_writer(&format!("metrics-challenge-{milestones}"), 120, 40);
    metric_clock(&mut d);
    if !milestones {
        d.app
            .productivity
            .update(|s| {
                s.achievements = false;
                Ok(())
            })
            .unwrap();
    }
    d.app.run_action(palette::Action::DailyChallenges);
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.assignments[0].record_id,
        "productivity-01"
    );
    d.key(KeyCode::Char('c'));
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.assignments[0].status,
        Status::Assigned
    );
    d.key(KeyCode::Char('a'));
    d.key(KeyCode::Char('c'));
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.assignments[0].status,
        Status::Accepted
    );
    d.key(KeyCode::Esc);
    d.app.paste(&"word ".repeat(50));
    d.ctrl('s');
    d.app.run_action(palette::Action::DailyChallenges);
    if !milestones {
        grimoire_core::productivity::Settings::load(&d.root)
            .unwrap()
            .update(|s| {
                s.notifications = !s.notifications;
                Ok(())
            })
            .unwrap();
    }
    d.key(KeyCode::Char('c'));
    let a = &d.app.productivity.day.as_ref().unwrap().value.assignments[0];
    assert_eq!(a.status, Status::Completed, "{}", d.app.msg);
    assert_eq!(a.evidence, Some(Evidence::Measured));
    assert_eq!(
        d.app
            .productivity
            .config
            .awards
            .iter()
            .any(|a| a.id.starts_with("challenge-")),
        milestones
    );
    if milestones {
        d.app
            .productivity
            .update(|s| {
                s.awards.retain(|a| !a.id.starts_with("challenge-"));
                Ok(())
            })
            .unwrap();
        d.app.productivity.unrecorded.added = 1;
        d.key(KeyCode::Char('c'));
        assert!(
            d.app
                .productivity
                .config
                .awards
                .iter()
                .any(|a| a.id.starts_with("challenge-"))
        );
        d.app.productivity.unrecorded = Default::default();
    }
    let awards = d.app.productivity.config.awards.len();
    d.key(KeyCode::Char('c'));
    assert_eq!(d.app.productivity.config.awards.len(), awards);
    let before = fs::read(
        d.root
            .join(".grimoire/writingdeck/challenges/2026-10-25.json"),
    )
    .unwrap();
    let mut restarted = Desk::open(d.root.clone(), 120, 40);
    metric_clock(&mut restarted);
    restarted.app.run_action(palette::Action::DailyChallenges);
    assert_eq!(
        fs::read(
            d.root
                .join(".grimoire/writingdeck/challenges/2026-10-25.json")
        )
        .unwrap(),
        before
    );
    assert_eq!(
        restarted
            .app
            .productivity
            .day
            .as_ref()
            .unwrap()
            .value
            .assignments[0]
            .evidence,
        Some(Evidence::Measured)
    );
}
#[test]
fn wros_productivity_creative_completion_stays_explicitly_self_reported() {
    use grimoire_core::challenges::{Category, Evidence, Status};
    let mut d = metric_writer("metrics-selfreport", 100, 30);
    metric_clock(&mut d);
    d.app
        .productivity
        .update(|s| {
            s.challenge_profile.categories = [Category::Creative].into_iter().collect();
            s.challenge_profile.difficulty = 1;
            Ok(())
        })
        .unwrap();
    d.app.run_action(palette::Action::DailyChallenges);
    d.key(KeyCode::Char('a'));
    d.key(KeyCode::Char('c'));
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.assignments[0].status,
        Status::Accepted
    );
    #[cfg(unix)]
    {
        let owner = fs::File::open(&d.root).unwrap();
        owner.try_lock().unwrap();
        d.key(KeyCode::Char('x'));
        assert_eq!(
            d.app.productivity.day.as_ref().unwrap().value.assignments[0].status,
            Status::Completed
        );
        assert!(
            d.app.msg.contains("Milestone not confirmed"),
            "{}",
            d.app.msg
        );
        assert!(
            !d.app
                .productivity
                .config
                .awards
                .iter()
                .any(|a| a.id.starts_with("challenge-"))
        );
    }
    d.key(KeyCode::Char('x'));
    d.key(KeyCode::Char('x'));
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.assignments[0].evidence,
        Some(Evidence::SelfReported)
    );
    assert_eq!(
        d.app
            .productivity
            .config
            .awards
            .iter()
            .filter(|award| award.id.starts_with("challenge-"))
            .count(),
        1
    );
    assert_eq!(
        metric_value(&d, grimoire_core::productivity::Metric::InputAdded),
        Some(0)
    );
}
#[test]
fn wros_productivity_reroll_is_explicit_preserves_acceptance_and_pasted_commands_are_ignored() {
    let mut d = metric_writer("metrics-reroll", 100, 30);
    metric_clock(&mut d);
    d.app.run_action(palette::Action::DailyChallenges);
    d.key(KeyCode::Char('a'));
    let old = d.app.productivity.day.as_ref().unwrap().value.assignments[0].clone();
    d.app.productivity.unrecorded.added = 1;
    d.key(KeyCode::Char('R'));
    d.app.productivity.unrecorded = Default::default();
    let day = &d.app.productivity.day.as_ref().unwrap().value;
    assert_ne!(day.assignments[0].record_id, old.record_id);
    assert_eq!(day.rerolls[0].old_assignment, old);
    let source = d.app.editor.text();
    let count = day.rerolls.len();
    let selected = d.app.editor.selection();
    d.ctrl('x');
    d.ctrl('v');
    d.ctrl('z');
    d.ctrl('r');
    d.app.on_drag(50, 10);
    assert_eq!(d.app.editor.text(), source);
    assert_eq!(d.app.editor.selection(), selected);
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.rerolls.len(),
        count
    );
}
#[test]
fn challenge_checks_the_saved_flag_when_a_running_timer_conflicts() {
    let mut d = metric_writer("challenge-timer-conflict", 100, 30);
    let clock = metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    d.app.run_action(palette::Action::DailyChallenges);
    let mut other = grimoire_core::productivity::Settings::load(&d.root).unwrap();
    other
        .update(|s| {
            s.challenges = false;
            Ok(())
        })
        .unwrap();
    clock.0.lock().unwrap().mono_ms += 2000;
    let before = d.app.productivity.day.as_ref().unwrap().value.clone();
    d.key(KeyCode::Char('R'));
    assert!(d.app.productivity.config.challenges);
    assert_eq!(d.app.productivity.day.as_ref().unwrap().value, before);
    other
        .update(|s| {
            s.challenges = true;
            s.notifications = !s.notifications;
            Ok(())
        })
        .unwrap();
    d.key(KeyCode::Char('a'));
    assert!(
        d.app.productivity.warning.contains("Sprint checkpoint"),
        "{}",
        d.app.productivity.warning
    );
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.assignments[0].status,
        grimoire_core::challenges::Status::Accepted
    );
}

#[test]
fn challenge_actions_recheck_recovery_before_mutating_the_day() {
    use grimoire_core::productivity::{Reading, Settings as SprintSettings};
    let mut d = metric_writer("challenge-handoff", 100, 30);
    metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    d.app.run_action(palette::Action::DailyChallenges);
    let at = d.app.productivity.clock.now();
    let mut settings = SprintSettings::load(&d.root).unwrap();
    settings
        .update(|s| {
            let sprint = s.sprint.as_mut().unwrap();
            sprint.resume(&at, Some(0))?;
            sprint.advance_reading(&at, Reading::Held);
            Ok(())
        })
        .unwrap();
    let mut recovered = crate::app::productivity::Productivity::load(&d.root);
    recovered.day = d.app.productivity.day.take();
    std::mem::swap(&mut recovered.clock, &mut d.app.productivity.clock);
    d.app.productivity = recovered;
    let path = d.root.join(".grimoire/writingdeck/productivity.json");
    let saved = fs::read(&path).unwrap();
    let before = d.app.productivity.day.as_ref().unwrap().value.clone();
    fs::write(&path, b"invalid").unwrap();
    for command in ['a', 'R', 'c', 'x'] {
        d.key(KeyCode::Char(command));
        assert!(
            d.app.msg.contains("challenge setting unreadable"),
            "{}",
            d.app.msg
        );
        assert_eq!(d.app.productivity.day.as_ref().unwrap().value, before);
    }
    fs::write(path, saved).unwrap();
    settings
        .update(|s| {
            s.challenges = false;
            Ok(())
        })
        .unwrap();
    d.key(KeyCode::Char('R'));
    assert!(!d.app.productivity.config.challenges);
    assert_eq!(d.app.productivity.day.as_ref().unwrap().value, before);
}

#[test]
fn wros_productivity_filter_draft_cancellation_and_explicit_save_do_not_regenerate_today() {
    let mut d = metric_writer("metrics-filters", 100, 30);
    metric_clock(&mut d);
    d.app.run_action(palette::Action::DailyChallenges);
    let old = d.app.productivity.day.as_ref().unwrap().value.clone();
    d.key(KeyCode::Char('f'));
    d.key(KeyCode::Char(' '));
    d.key(KeyCode::Esc);
    assert_eq!(
        d.app.productivity.config.challenge_profile.categories.len(),
        10
    );
    d.key(KeyCode::Char('f'));
    d.key(KeyCode::Char(' '));
    d.key(KeyCode::Enter);
    assert_eq!(
        d.app.productivity.config.challenge_profile.categories.len(),
        9
    );
    assert_eq!(d.app.productivity.day.as_ref().unwrap().value, old);
}
#[test]
fn wros_productivity_word_sprint_pause_resume_and_breaks_preserve_edits_and_real_time() {
    use grimoire_core::productivity::SprintStatus;
    let mut d = metric_writer("metrics-sprint", 100, 30);
    let clock = metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    d.app.paste("one ");
    d.ctrl('s');
    d.app.run_action(palette::Action::AdvancedSprints);
    metric_advance(&clock, 1000);
    d.key(KeyCode::Char('p'));
    assert_eq!(
        d.app.productivity.sprint.as_ref().unwrap().status,
        SprintStatus::Paused
    );
    d.key(KeyCode::Esc);
    d.app.paste("excluded ");
    d.ctrl('s');
    d.app.run_action(palette::Action::AdvancedSprints);
    metric_advance(&clock, 1000);
    d.key(KeyCode::Char('p'));
    d.key(KeyCode::Char('b'));
    metric_field(&mut d, "1");
    assert!(
        d.app
            .productivity
            .sprint
            .as_ref()
            .unwrap()
            .break_timer
            .is_some()
    );
    metric_advance(&clock, 60_000);
    assert!(d.app.checkpoint_productivity(true));
    assert_eq!(d.app.productivity.sprint.as_ref().unwrap().breaks.len(), 1);
    assert!(
        d.app
            .productivity
            .sprint
            .as_ref()
            .unwrap()
            .effective_paused()
    );
    d.key(KeyCode::Char('p'));
    d.key(KeyCode::Esc);
    d.app.paste("two three ");
    d.ctrl('s');
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert_eq!(s.status, SprintStatus::Completed);
    assert_eq!(s.progress, 3);
    assert_eq!(s.elapsed_ms, 1000);
    assert!(d.app.editor.text().contains("excluded"));
}
#[test]
fn wros_productivity_no_editing_experiment_reports_deletions_without_blocking_or_losing_them() {
    let mut d = metric_writer("metrics-noedit", 100, 30);
    let clock = metric_clock(&mut d);
    d.app.paste("existing words");
    d.ctrl('s');
    metric_new_sprint(&mut d, 3, "1");
    d.key(KeyCode::Esc);
    d.app.editor.scene_end();
    d.key(KeyCode::Backspace);
    d.ctrl('s');
    assert!(
        d.app
            .productivity
            .sprint
            .as_ref()
            .unwrap()
            .deletion_observed
    );
    assert!(!d.app.editor.text().ends_with("words"));
    metric_advance(&clock, 60_000);
    d.app.checkpoint_productivity(true);
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert_eq!(
        s.status,
        grimoire_core::productivity::SprintStatus::Completed
    );
    assert!(
        !d.app
            .productivity
            .config
            .awards
            .iter()
            .any(|a| a.id == format!("sprint-{}", s.id))
    );
    d.ctrl('z');
    assert!(d.app.editor.text().ends_with("words"));
}
#[test]
fn wros_productivity_sprint_restart_requires_resume_and_never_adds_offline_time() {
    let mut d = metric_writer("metrics-sprint-restart", 100, 30);
    let clock = metric_clock(&mut d);
    metric_new_sprint(&mut d, 0, "1");
    metric_advance(&clock, 5000);
    d.app.checkpoint_productivity(true);
    assert!(d.app.try_quit());
    let mut restarted = Desk::open(d.root.clone(), 100, 30);
    let clock = metric_clock(&mut restarted);
    metric_advance(&clock, 3_600_000);
    restarted.app.checkpoint_productivity(true);
    let s = restarted.app.productivity.sprint.as_ref().unwrap();
    assert!(s.effective_paused());
    assert_eq!(s.elapsed_ms, 5000);
    restarted.app.run_action(palette::Action::AdvancedSprints);
    restarted.key(KeyCode::Char('p'));
    metric_advance(&clock, 55000);
    restarted.app.checkpoint_productivity(true);
    assert_eq!(
        restarted
            .app
            .productivity
            .sprint
            .as_ref()
            .unwrap()
            .elapsed_ms,
        60000
    );
}
#[test]
fn wros_productivity_failed_ledger_write_keeps_pending_records_blocks_normal_quit_and_retry_is_idempotent()
 {
    let mut d = metric_writer("metrics-ledger-fail", 100, 30);
    metric_clock(&mut d);
    d.typed("first ");
    d.ctrl('s');
    let directory = d.root.join(".grimoire/writingdeck/ledger/2026-10-25");
    let file = fs::read_dir(&directory)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let old = fs::read(&file).unwrap();
    let future = b"{\"version\":999,\"retain\":true}";
    fs::write(&file, future).unwrap();
    d.typed("second ");
    d.ctrl('s');
    assert!(
        fs::read_to_string(first_scene(&d.root))
            .unwrap()
            .contains("second")
    );
    assert!(d.app.productivity.ledger.pending_count() > 0);
    assert!(!d.app.try_quit());
    assert_eq!(fs::read(&file).unwrap(), future);
    fs::write(&file, old).unwrap();
    d.app.reload_productivity();
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    assert_eq!(
        metric_totals(&d, grimoire_core::accounting::Role::Manuscript)
            .typed
            .added,
        2
    );
    assert!(d.app.try_quit());
    assert_eq!(
        grimoire_core::accounting::Ledger::load(&d.root).known.len(),
        2
    );
}
#[test]
fn wros_productivity_unknown_settings_are_preserved_and_never_stop_original_markdown_saving() {
    let root = book("metrics-future-settings", true);
    fs::create_dir_all(root.join(".grimoire/writingdeck")).unwrap();
    let future = b"{\"version\":999,\"future\":{\"retain\":true}}";
    fs::write(root.join(".grimoire/writingdeck/productivity.json"), future).unwrap();
    let mut d = Desk::open(root, 100, 30);
    d.app.focus = d.app.editor_focus();
    d.typed("original safe words");
    d.ctrl('s');
    assert!(d.app.productivity.store.is_none());
    assert!(d.app.try_quit());
    assert_eq!(
        fs::read(d.root.join(".grimoire/writingdeck/productivity.json")).unwrap(),
        future
    );
    assert!(
        fs::read_to_string(first_scene(&d.root))
            .unwrap()
            .contains("original safe words")
    );
    assert!(d.app.productivity.ledger.known.is_empty());
}
#[test]
fn wros_productivity_optional_badge_write_failure_does_not_punish_or_block_saved_prose_and_ledger()
{
    let mut d = metric_writer("metrics-optional-fail", 100, 30);
    metric_clock(&mut d);
    let file = d.root.join(".grimoire/writingdeck/productivity.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let future = b"{\"version\":999,\"keep\":true}";
    fs::write(&file, future).unwrap();
    d.typed("genuine word");
    d.ctrl('s');
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    assert!(d.app.try_quit(), "{}", d.app.msg);
    assert_eq!(fs::read(file).unwrap(), future);
    assert!(
        fs::read_to_string(first_scene(&d.root))
            .unwrap()
            .contains("genuine word")
    );
}
#[test]
fn wros_productivity_disable_everything_keeps_source_typing_and_existing_collection() {
    let mut d = metric_writer("metrics-disabled", 100, 30);
    metric_clock(&mut d);
    d.typed("first ");
    d.ctrl('s');
    let earned = d.app.productivity.config.awards.len();
    assert!(earned > 0);
    let known = d.app.productivity.ledger.known.len();
    d.app.run_action(palette::Action::Productivity);
    for key in ['t', 'a', 'd'] {
        d.key(KeyCode::Char(key));
    }
    assert!(
        !d.app.productivity.config.tracking
            && !d.app.productivity.config.achievements
            && !d.app.productivity.config.challenges
    );
    d.key(KeyCode::Esc);
    d.typed("more source words ");
    d.ctrl('s');
    assert_eq!(d.app.productivity.ledger.known.len(), known);
    assert_eq!(d.app.productivity.config.awards.len(), earned);
    d.app.run_action(palette::Action::DailyChallenges);
    assert!(d.app.productivity.day.is_none());
    assert!(
        !d.root
            .join(".grimoire/writingdeck/challenges/2026-10-25.json")
            .exists()
    );
}
#[test]
fn wros_productivity_draw_is_cached_and_does_not_create_events_or_assignments() {
    let mut d = metric_writer("metrics-pure-draw", 80, 24);
    metric_clock(&mut d);
    let n = d.app.productivity.ledger.known.len();
    for _ in 0..12 {
        d.draw();
    }
    assert_eq!(d.app.productivity.ledger.known.len(), n);
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    assert!(!d.root.join(".grimoire/writingdeck/challenges").exists());
    assert!(!d.root.join(".grimoire/writingdeck/ledger").exists());
}
#[test]
fn wros_productivity_current_goals_never_derive_gross_or_time_from_existing_source() {
    let root = book("metrics-native-only", true);
    let scene = first_scene(&root);
    fs::write(
        &scene,
        "---\ntitle: Existing\n---\n\nExisting source has five words.\n",
    )
    .unwrap();
    let mut d = Desk::open(root, 100, 30);
    metric_clock(&mut d);
    d.app.run_action(palette::Action::Productivity);
    assert_eq!(
        metric_value(&d, grimoire_core::productivity::Metric::TypedAdded),
        Some(0)
    );
    assert_eq!(
        metric_value(&d, grimoire_core::productivity::Metric::ActiveMinutes),
        Some(0)
    );
    assert_eq!(
        metric_value(&d, grimoire_core::productivity::Metric::ManuscriptWords),
        Some(5)
    );
    assert!(d.app.productivity.ledger.known.is_empty());
}
#[test]
fn wros_productivity_tutorial_18_20_21_require_real_persisted_actions_and_never_a_next_button() {
    use crate::app::wros::Page;
    let root = std::env::temp_dir().join(format!("wd-metrics-tutorial-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    grimoire_core::tutorial::create_demo(&root).unwrap();
    let mut d = Desk::open(root, 120, 40);
    metric_clock(&mut d);
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 18 });
    d.key(KeyCode::Enter);
    assert_eq!(d.app.deck.progress.active, Some(18));
    d.key(KeyCode::Char('n'));
    assert!(!d.app.deck.progress.completed.contains(&18));
    d.key(KeyCode::Char(' '));
    assert!(d.app.deck.progress.completed.contains(&18));
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 20 });
    d.key(KeyCode::Enter);
    if !d.app.deck.progress.completed.contains(&20) {
        d.key(KeyCode::Esc);
        d.app.focus = d.app.editor_focus();
        d.app.editor.scene_end();
        d.typed(" lessonWord ");
        d.ctrl('s');
        d.app.run_action(palette::Action::Achievements);
    }
    assert!(d.app.deck.progress.completed.contains(&20));
    assert!(!d.app.productivity.config.awards.is_empty());
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 21 });
    d.key(KeyCode::Enter);
    assert!(!d.app.deck.progress.completed.contains(&21));
    d.key(KeyCode::Char('a'));
    d.key(KeyCode::Esc);
    d.app.focus = d.app.editor_focus();
    d.app.editor.scene_end();
    d.app.paste(&format!(" {}", "exercise ".repeat(50)));
    d.ctrl('s');
    d.app.run_action(palette::Action::DailyChallenges);
    d.key(KeyCode::Char('c'));
    assert!(d.app.deck.progress.completed.contains(&21), "{}", d.app.msg);
    let saved = grimoire_core::tutorial::Store::load(&d.root).unwrap();
    assert!(
        [18, 20, 21]
            .iter()
            .all(|id| saved.progress.completed.contains(id))
    );
}
#[test]
fn wros_productivity_discoverable_short_menu_has_every_tool_and_correct_nested_back() {
    use crate::palette::{Side, Title};
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 50)] {
        let mut d = metric_writer(&format!("metrics-menu-{w}"), w, h);
        d.menu(&["Tools", "Progress"]);
        assert!(matches!(
            d.app.overlay,
            Overlay::Bar {
                side: Some((Side::Practice, _)),
                ..
            }
        ));
        let rows = d.app.side_rows(Side::Practice);
        for (i, row) in rows.iter().enumerate() {
            if let Overlay::Bar {
                side: Some((_, at)),
                ..
            } = &mut d.app.overlay
            {
                *at = i;
            }
            d.draw();
            assert!(
                d.shows(&format!("▸ {}", row.label)),
                "{} at {w}x{h}",
                row.label
            );
        }
        d.key(KeyCode::Esc);
        assert!(matches!(
            d.app.overlay,
            Overlay::Bar {
                title: Title::Tools,
                side: None,
                open: true,
                ..
            }
        ));
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);
    }
}
#[test]
fn wros_productivity_tick_finalizes_due_timer_after_flushing_actual_pending_input() {
    let mut d = metric_writer("metrics-due-pending", 100, 30);
    let clock = metric_clock(&mut d);
    metric_new_sprint(&mut d, 0, "1");
    d.key(KeyCode::Esc);
    d.app.paste("pending actual words ");
    assert_eq!(d.app.productivity.ledger.pending_count(), 1);
    metric_advance(&clock, 60000);
    d.app.tick_productivity();
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert_eq!(
        s.status,
        grimoire_core::productivity::SprintStatus::Completed
    );
    assert_eq!(s.progress, 3);
    assert_eq!(s.elapsed_ms, 60000);
    assert!(
        d.app
            .productivity
            .config
            .awards
            .iter()
            .any(|a| a.id == format!("sprint-{}", s.id))
    );
}
#[test]
fn wros_productivity_reload_detects_un_ticked_timer_conflict_and_keeps_external_and_local_states() {
    let mut d = metric_writer("metrics-live-conflict", 100, 30);
    let clock = metric_clock(&mut d);
    metric_new_sprint(&mut d, 0, "2");
    let file = d.root.join(".grimoire/writingdeck/productivity.json");
    let mut external = d.app.productivity.config.clone();
    external.sprint.as_mut().unwrap().status = grimoire_core::productivity::SprintStatus::Stopped;
    let bytes = serde_json::to_vec_pretty(&external).unwrap();
    fs::write(&file, &bytes).unwrap();
    metric_advance(&clock, 5000);
    d.app.reload_productivity();
    assert_eq!(d.app.productivity.sprint.as_ref().unwrap().elapsed_ms, 5000);
    assert_eq!(
        d.app.productivity.sprint.as_ref().unwrap().status,
        grimoire_core::productivity::SprintStatus::Running
    );
    assert!(d.app.productivity.warning.contains("Conflicting"));
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert!(!d.app.try_quit());
    assert_eq!(fs::read(&file).unwrap(), bytes);
}
#[test]
fn wros_productivity_midnight_cache_and_repeated_day_retrieve_frozen_assignments_without_guessing_history()
 {
    let mut d = metric_writer("metrics-civil-days", 100, 30);
    let clock = metric_clock(&mut d);
    d.app.run_action(palette::Action::DailyChallenges);
    let first = d.app.productivity.day.as_ref().unwrap().value.clone();
    metric_advance(&clock, 86_400_000);
    d.app.tick_productivity();
    assert_eq!(d.app.productivity.stats_date, "2026-10-26");
    assert!(d.app.productivity.summary.starts_with("2026-10-26"));
    d.app.run_action(palette::Action::DailyChallenges);
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.date,
        "2026-10-26"
    );
    d.key(KeyCode::Left);
    assert_eq!(d.app.productivity.day.as_ref().unwrap().value, first);
    d.key(KeyCode::Left);
    assert!(d.app.productivity.day.is_none());
    assert!(
        !d.root
            .join(".grimoire/writingdeck/challenges/2026-10-24.json")
            .exists()
    );
}
#[test]
fn wros_productivity_challenge_sprint_uses_remaining_target_and_frozen_accepted_mode_and_footnote_policy()
 {
    use grimoire_core::{accounting::Mode, productivity::SprintStatus};
    let mut d = metric_writer("metrics-challenge-sprint", 100, 30);
    metric_clock(&mut d);
    d.app.run_action(palette::Action::DailyChallenges);
    d.key(KeyCode::Char('a'));
    d.key(KeyCode::Esc);
    d.app.paste(&"word ".repeat(20));
    d.ctrl('s');
    d.app.run_action(palette::Action::Productivity);
    d.key(KeyCode::Char('f'));
    d.key(KeyCode::Char('m'));
    assert_eq!(d.app.productivity.config.mode, Mode::Revision);
    assert!(!d.app.productivity.config.include_footnotes);
    metric_new_sprint(&mut d, 4, "99");
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert_eq!(s.target, 30);
    assert_eq!(s.mode, Some(Mode::Drafting));
    assert!(s.include_footnotes);
    assert_eq!(s.challenge.as_ref().unwrap().0, "2026-10-25");
    d.key(KeyCode::Esc);
    d.app.paste(&"revision ".repeat(50));
    d.ctrl('s');
    assert_ne!(
        d.app.productivity.sprint.as_ref().unwrap().status,
        SprintStatus::Completed
    );
    d.app.run_action(palette::Action::Productivity);
    d.key(KeyCode::Char('m'));
    d.key(KeyCode::Char('m'));
    d.key(KeyCode::Esc);
    d.app.paste(&"draft ".repeat(30));
    d.ctrl('s');
    assert_eq!(
        d.app.productivity.sprint.as_ref().unwrap().status,
        SprintStatus::Completed
    );
    d.app.run_action(palette::Action::DailyChallenges);
    d.key(KeyCode::Char('c'));
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.assignments[0].evidence,
        Some(grimoire_core::challenges::Evidence::Measured)
    );
}
#[test]
fn wros_productivity_unknown_challenge_day_is_preserved_while_original_prose_and_metrics_save() {
    let mut d = metric_writer("metrics-future-day", 100, 30);
    metric_clock(&mut d);
    let file = d
        .root
        .join(".grimoire/writingdeck/challenges/2026-10-25.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let bytes = b"{\"version\":999,\"future_assignment\":\"retain\"}";
    fs::write(&file, bytes).unwrap();
    d.app.run_action(palette::Action::DailyChallenges);
    assert!(d.app.productivity.day.is_none());
    d.key(KeyCode::Char('R'));
    assert_eq!(fs::read(&file).unwrap(), bytes);
    d.key(KeyCode::Esc);
    d.typed("source safe ");
    d.ctrl('s');
    assert_eq!(
        metric_totals(&d, grimoire_core::accounting::Role::Manuscript)
            .typed
            .added,
        2
    );
    assert!(d.app.try_quit());
    assert_eq!(fs::read(&file).unwrap(), bytes);
}
#[test]
fn wros_productivity_oversize_word_gap_is_unavailable_not_a_fake_zero_or_complete_word_sprint() {
    let mut d = metric_writer("metrics-word-gap", 100, 30);
    metric_clock(&mut d);
    d.app.paste(&"word ".repeat(52_500));
    d.ctrl('s');
    assert_eq!(
        metric_value(&d, grimoire_core::productivity::Metric::InputAdded),
        None
    );
    assert!(d.app.productivity.summary.contains("unavailable"));
    metric_new_sprint(&mut d, 0, "1");
    d.key(KeyCode::Char('x'));
    d.key(KeyCode::Char('n'));
    d.key(KeyCode::Down);
    d.key(KeyCode::Enter);
    metric_field(&mut d, "3");
    assert_ne!(
        d.app.productivity.sprint.as_ref().unwrap().kind,
        grimoire_core::productivity::SprintKind::Words
    );
    assert!(
        d.app.msg.contains("requires complete recorded metrics"),
        "{}",
        d.app.msg
    );
}
#[test]
fn wros_productivity_real_saved_finished_statuses_award_scene_and_chapter_references_without_copying_prose()
 {
    let mut d = metric_writer("metrics-finished-status", 100, 30);
    metric_clock(&mut d);
    let scenes: Vec<_> = d
        .app
        .project
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == grimoire_core::project::Kind::Scene && n.in_manuscript)
        .map(|(i, _)| i)
        .collect();
    for i in &scenes {
        d.app
            .run_action(palette::Action::Open(d.app.project.nodes[*i].path.clone()));
        d.app.run_action(palette::Action::Details);
        for _ in 0..3 {
            d.key(KeyCode::Right);
        }
        d.key(KeyCode::Enter);
        d.app.commit_saves();
        assert_eq!(
            d.app.project.nodes[*i].meta("status").as_deref(),
            Some("done")
        );
    }
    let awards: Vec<_> = d
        .app
        .productivity
        .config
        .awards
        .iter()
        .filter(|a| a.source.is_some())
        .collect();
    assert!(awards.len() > scenes.len());
    assert!(
        awards
            .iter()
            .all(|a| !a.measured && a.source.as_ref().unwrap().starts_with("manuscript"))
    );
    let count = awards.len();
    d.app.save();
    assert_eq!(
        d.app
            .productivity
            .config
            .awards
            .iter()
            .filter(|a| a.source.is_some())
            .count(),
        count
    );
}
#[test]
fn wros_productivity_empty_collection_and_subjective_challenge_do_not_complete_lessons_20_or_21() {
    use crate::app::wros::Page;
    let root = std::env::temp_dir().join(format!("wd-metrics-notutorial-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    grimoire_core::tutorial::create_demo(&root).unwrap();
    let mut d = Desk::open(root, 100, 30);
    metric_clock(&mut d);
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 20 });
    d.key(KeyCode::Enter);
    assert!(d.app.productivity.config.awards.is_empty());
    assert!(!d.app.deck.progress.completed.contains(&20));
    d.app
        .productivity
        .update(|s| {
            s.challenge_profile.categories = [grimoire_core::challenges::Category::Creative]
                .into_iter()
                .collect();
            Ok(())
        })
        .unwrap();
    d.app.overlay = Overlay::Deck(Page::Lesson { id: 21 });
    d.key(KeyCode::Enter);
    d.key(KeyCode::Char('a'));
    d.key(KeyCode::Char('x'));
    assert_eq!(
        d.app.productivity.day.as_ref().unwrap().value.assignments[0].evidence,
        Some(grimoire_core::challenges::Evidence::SelfReported)
    );
    assert!(!d.app.deck.progress.completed.contains(&21));
}

#[path = "spark_ui_tests.rs"]
mod spark_ui_tests;

#[path = "outline_bundle_ui_tests.rs"]
mod outline_bundle_ui_tests;
#[path = "outline_placement_ui_tests.rs"]
mod outline_placement_ui_tests;
#[path = "study_ui_tests.rs"]
mod study_ui_tests;

#[path = "outline_connection_ui_tests.rs"]
mod outline_connection_ui_tests;
#[path = "outline_inspector_ui_tests.rs"]
mod outline_inspector_ui_tests;

#[path = "outline_placement_r112_ui_tests.rs"]
mod outline_placement_r112_ui_tests;

#[path = "outline_markdown_export_ui_tests.rs"]
mod outline_markdown_export_ui_tests;

#[path = "outline_locations_r126_ui_tests.rs"]
mod outline_locations_r126_ui_tests;

#[path = "shell_ui_tests.rs"]
mod shell_ui_tests;

#[path = "checks_ui_tests.rs"]
mod checks_ui_tests;

#[path = "lexicon_ui_tests.rs"]
#[cfg(target_os = "linux")]
mod lexicon_ui_tests;

#[path = "prose_ui_tests.rs"]
#[cfg(target_os = "linux")]
mod prose_ui_tests;

#[path = "review_notes_ui_tests.rs"]
mod review_notes_ui_tests;

#[path = "footnote_insert_ui_tests.rs"]
mod footnote_insert_ui_tests;

#[path = "footnote_navigator_ui_tests.rs"]
mod footnote_navigator_ui_tests;

#[path = "footnote_context_ui_tests.rs"]
mod footnote_context_ui_tests;

#[path = "argon_writing_ui_tests.rs"]
mod argon_writing_ui_tests;

#[path = "knowledge_ui_tests.rs"]
mod knowledge_ui_tests;

#[path = "backup_ui_tests.rs"]
mod backup_ui_tests;

#[path = "bar_ui_tests.rs"]
mod bar_ui_tests;

#[cfg(target_os = "linux")]
#[path = "desk_bar_ui_tests.rs"]
mod desk_bar_ui_tests;
#[cfg(target_os = "linux")]
#[path = "desk_views_ui_tests.rs"]
mod desk_views_ui_tests;

#[path = "forget_ui_tests.rs"]
mod forget_ui_tests;
#[path = "lid_ui_tests.rs"]
mod lid_ui_tests;
#[path = "menu_map_ui_tests.rs"]
mod menu_map_ui_tests;
#[path = "new_format_ui_tests.rs"]
mod new_format_ui_tests;
#[path = "page_ui_tests.rs"]
mod page_ui_tests;
#[cfg(target_os = "linux")]
#[path = "page_view_ui_tests.rs"]
mod page_view_ui_tests;
#[path = "pins_ui_tests.rs"]
mod pins_ui_tests;
#[path = "session_ui_tests.rs"]
mod session_ui_tests;
#[path = "tutorial_ui_tests.rs"]
mod tutorial_ui_tests;

#[path = "project_names_ui_tests.rs"]
mod project_names_ui_tests;

/// In many themes the quiet grey all but vanishes on the selection colour
/// (Tokyo Night: 1.5 to 1). On the finished frame nothing on a highlight or
/// a button is that faint, in any theme.
#[test]
fn words_on_a_highlight_read_in_every_theme() {
    use crate::theme::{contrast, presets};
    use crate::ui::{LEGIBLE, keep_highlights_legible};
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Style;
    let mut too_faint_before = 0;
    for t in presets() {
        let pairs = [
            (t.dim, t.sel),
            (t.accent, t.sel),
            (t.text, t.sel),
            (t.sun, t.sel),
            (t.sel, t.accent),
            (t.dim, t.accent),
        ];
        let area = Rect::new(0, 0, pairs.len() as u16, 1);
        let mut buf = Buffer::empty(area);
        for (x, (fg, bg)) in pairs.iter().enumerate() {
            buf.set_string(x as u16, 0, "a", Style::default().fg(*fg).bg(*bg));
            if contrast(*fg, *bg).is_some_and(|c| c < LEGIBLE) {
                too_faint_before += 1;
            }
        }
        keep_highlights_legible(&mut buf, &t, area);
        for x in 0..pairs.len() as u16 {
            let cell = buf.cell((x, 0)).expect("in the buffer");
            let c = contrast(cell.fg, cell.bg).expect("themes are true colour");
            assert!(
                c >= LEGIBLE,
                "{}: {:?} on {:?} is {c:.2} to 1",
                t.name,
                cell.fg,
                cell.bg
            );
        }
        // A colour that already reads is left as the theme chose it.
        let area = Rect::new(0, 0, 1, 1);
        let mut buf = Buffer::empty(area);
        buf.set_string(0, 0, "a", Style::default().fg(t.text).bg(t.sel));
        keep_highlights_legible(&mut buf, &t, area);
        if contrast(t.text, t.sel).is_some_and(|c| c >= LEGIBLE) {
            assert_eq!(buf.cell((0, 0)).expect("there").fg, t.text, "{}", t.name);
        }
    }
    assert!(
        too_faint_before > 10,
        "the themes no longer need this ({too_faint_before})"
    );
}

/// Pasted over a list, every letter would run as a key: "Tuesday" on the
/// corkboard sent a scene to the Trash and answered yes.
#[test]
fn a_paste_only_goes_where_words_can_be_typed() {
    let mut d = Desk::open(book("paste-box", true), 150, 44);
    d.key(KeyCode::Char('b'));
    assert!(matches!(d.app.overlay, Overlay::Cork { .. }));
    assert!(
        !d.app.overlay_takes_text(),
        "a board has no box to paste in"
    );
    d.key(KeyCode::Char('r'));
    assert!(matches!(d.app.overlay, Overlay::Rename { .. }));
    assert!(d.app.overlay_takes_text());
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
    assert!(!d.app.overlay_takes_text(), "nor has the menu");
}

#[test]
fn a_paste_leaves_the_wros_settings_list_alone_and_types_in_a_field() {
    use crate::app::{shell::Route, wros::Page};

    let mut d = Desk::open(book("paste-settings", true), 120, 40);
    d.app.open_settings_page(Route::WritingManuscript);
    d.draw();
    let before = d.rows();
    let author = d.app.project.meta.author.clone();
    let text = "Tuesday\tWren";
    assert!(!dispatch_event(
        &mut d.app,
        Event::Paste(text.into()),
        &mut d.armed,
    ));
    d.draw();
    assert_eq!(d.app.overlay, Overlay::Deck(Page::Settings));
    assert_eq!(d.app.deck.shell.nav.current(), Route::WritingManuscript);
    assert_eq!(d.rows(), before);

    d.choose("Author details…");
    assert!(!dispatch_event(
        &mut d.app,
        Event::Paste(text.into()),
        &mut d.armed,
    ));
    let Overlay::Author { sel, fields, .. } = &d.app.overlay else {
        panic!("the author details are still open");
    };
    assert_eq!(*sel, 0);
    assert_eq!(fields[0], format!("{author}Tuesday Wren"));
    assert_eq!(d.app.project.meta.author, author);
}

#[test]
fn the_corkboard_gives_the_page_back_to_whoever_was_writing() {
    let mut d = Desk::open(book("cork-focus", true), 150, 44);
    d.app.focus = Focus::Editor;
    d.app.open_cork();
    assert!(matches!(d.app.overlay, Overlay::Cork { .. }));
    d.key(KeyCode::Char('>'));
    d.key(KeyCode::Esc);
    assert!(matches!(d.app.overlay, Overlay::None));
    assert_eq!(
        d.app.focus,
        Focus::Editor,
        "typing must not land in the outline"
    );
}

#[test]
fn the_wheel_looks_down_the_outline_and_it_stays_there() {
    let mut d = Desk::open(book("tree-wheel", true), 100, 16);
    d.draw();
    let (x, y) = (d.app.rect_tree.x + 1, d.app.rect_tree.y + 1);
    // Far enough that the highlighted scene is off the top of the pane.
    for _ in 0..4 {
        d.app.on_scroll(x, y, true);
        d.draw();
    }
    assert!(
        d.app.tree_scroll > d.app.sel,
        "the outline snapped back to the highlight"
    );
    // Moving the highlight brings the view back to it.
    d.key(KeyCode::Down);
    d.draw();
    let height = d.app.rect_tree.height as usize;
    assert!(d.app.sel >= d.app.tree_scroll && d.app.sel < d.app.tree_scroll + height);
}

#[test]
fn undo_does_nothing_to_the_page_behind_a_box() {
    let mut d = Desk::open(book("undo-box", true), 120, 40);
    d.app.focus = Focus::Editor;
    d.typed("Kept words");
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
    d.ctrl('z');
    d.ctrl('x');
    d.key(KeyCode::Esc);
    assert!(d.app.editor.text().contains("Kept words"));
}

/// A one-line box has a caret: a name is mended in the middle, not rubbed
/// out from the end.
#[test]
fn a_name_is_mended_in_the_middle_of_the_rename_box() {
    let mut d = Desk::open(book("caret-rename", true), 120, 40);
    d.key(KeyCode::Char('r'));
    let Overlay::Rename { buf, .. } = &d.app.overlay else {
        panic!("r renames");
    };
    let old = buf.clone();
    // Keep the old name, go to its start, and put a word in front.
    d.key(KeyCode::Home);
    d.typed("The ");
    assert!(d.shows(&format!("The {old}")), "{}", d.rows().join("\n"));
    // Delete takes the letter under the caret; the rest stays.
    d.key(KeyCode::Delete);
    let Overlay::Rename { buf, .. } = &d.app.overlay else {
        panic!("still renaming");
    };
    assert_eq!(*buf, format!("The {}", &old[1..]));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.caret, None);
}

/// `d` on the Trash itself empties it, after asking; and nothing new is
/// made from inside it (a scene started there used to land in the manuscript).
#[test]
fn the_trash_empties_after_asking_and_nothing_starts_in_it() {
    let root = book("empty-trash", true);
    let mut d = Desk::open(root.clone(), 120, 44);
    let trash = grimoire_core::project::trash_dir(&root);
    // A scene goes to the Trash.
    d.key(KeyCode::Char('d'));
    d.key(KeyCode::Char('y'));
    assert_eq!(
        fs::read_dir(&trash).unwrap().flatten().count(),
        2,
        "it and .origins"
    );
    // Onto the Trash section itself.
    let at = d
        .app
        .visible
        .iter()
        .position(|&i| d.app.project.nodes[i].path == trash)
        .expect("the Trash shows in the outline");
    d.app.sel = at;
    let scenes = d.app.project.nodes.len();
    d.key(KeyCode::Char('n'));
    assert!(
        matches!(d.app.overlay, Overlay::None),
        "nothing starts here"
    );
    assert!(d.app.msg.contains("Trash"), "{}", d.app.msg);
    assert_eq!(d.app.project.nodes.len(), scenes);
    d.key(KeyCode::Char('d'));
    assert!(d.shows("EMPTY THE TRASH"), "{}", d.rows().join("\n"));
    assert!(d.shows("for good"));
    // Esc keeps everything.
    d.key(KeyCode::Esc);
    assert_eq!(fs::read_dir(&trash).unwrap().flatten().count(), 2);
    // A restore from backup puts another file at the same path before the answer.
    d.key(KeyCode::Char('d'));
    let item = fs::read_dir(&trash)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|e| e == "md"))
        .unwrap();
    let restored = trash.join(".restored");
    fs::write(&restored, "Restored just now.").unwrap();
    fs::rename(&restored, &item).unwrap();
    d.key(KeyCode::Char('y'));
    assert_eq!(fs::read_to_string(&item).unwrap(), "Restored just now.");
    assert!(d.app.msg.contains("nothing was deleted"), "{}", d.app.msg);
    let on = d.app.project.nodes.iter().position(|n| n.path == item);
    d.app.reveal(on.unwrap());
    d.key(KeyCode::Char('d'));
    fs::write(&restored, "Restored again.").unwrap();
    fs::rename(&restored, &item).unwrap();
    d.key(KeyCode::Char('y'));
    assert!(item.exists());
    assert!(d.app.msg.contains("nothing was deleted"), "{}", d.app.msg);
    // Another window saves a scene inside a folder that is there, however deep.
    let deep = trash.join("1-act/chapter");
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("01.md"), "Before.").unwrap();
    let _ = d.app.reload_tree();
    let onto_trash = |d: &mut Desk| {
        d.app.sel = d
            .app
            .visible
            .iter()
            .position(|&i| d.app.project.nodes[i].path == trash)
            .unwrap();
        d.key(KeyCode::Char('d'));
    };
    onto_trash(&mut d);
    fs::write(deep.join("new"), "Saved just now.").unwrap();
    fs::rename(deep.join("new"), deep.join("01.md")).unwrap();
    d.key(KeyCode::Char('y'));
    assert_eq!(
        fs::read_to_string(deep.join("01.md")).unwrap(),
        "Saved just now."
    );
    // An edit here that wasn't saved yet doesn't count as a change.
    let item = trash.join("2-edited.md");
    fs::write(&item, "Saved.").unwrap();
    let _ = d.app.reload_tree();
    let i = d.app.project.nodes.iter().position(|n| n.path == item);
    d.app.reveal(i.unwrap());
    d.app.project.nodes[i.unwrap()].body = "Typed.".into();
    d.app.project.nodes[i.unwrap()].dirty = true;
    d.key(KeyCode::Char('d'));
    d.key(KeyCode::Char('y'));
    assert!(!item.exists(), "{}", d.app.msg);
    onto_trash(&mut d);
    d.key(KeyCode::Char('y'));
    assert_eq!(fs::read_dir(&trash).unwrap().flatten().count(), 0);
    assert!(trash.is_dir(), "the Trash itself stays");
    assert_eq!(d.app.msg, "the Trash is empty");
    // And again there's nothing to ask about.
    d.app.sel = d
        .app
        .visible
        .iter()
        .position(|&i| d.app.project.nodes[i].path == trash)
        .expect("still there");
    d.key(KeyCode::Char('d'));
    assert!(matches!(d.app.overlay, Overlay::None));
}

#[test]
fn empty_trash_deletes_only_what_the_prompt_named() {
    let root = book("empty-trash-after-prompt", true);
    let scene = first_scene(&root);
    let old = project::trash(&root, &scene).unwrap();
    let gone = old.with_file_name("02-gone.md");
    fs::write(&gone, "Already in the Trash when asked.").unwrap();
    let mut d = Desk::open(root.clone(), 120, 44);
    d.app.start_empty_trash();
    d.draw();
    assert!(d.shows("all 2 things in the Trash"));
    fs::remove_file(&gone).unwrap();

    let arrived = old.with_file_name("03-synced.md");
    fs::write(&arrived, "Words parked by sync after the prompt.").unwrap();
    d.key(KeyCode::Char('y'));

    assert!(!old.exists());
    assert_eq!(
        fs::read_to_string(arrived).unwrap(),
        "Words parked by sync after the prompt."
    );
    assert!(d.app.msg.contains("other items remain in the Trash"));

    // One of several that changes before the answer stays, and that is said.
    let one = arrived_again(&trash_of(&root), "04-one.md", "One.");
    let two = arrived_again(&trash_of(&root), "05-two.md", "Two.");
    let mut d = Desk::open(root.clone(), 120, 44);
    d.app.start_empty_trash();
    arrived_again(&trash_of(&root), "05-two.md", "Two, once more.");
    d.key(KeyCode::Char('y'));
    assert!(!one.exists());
    assert_eq!(fs::read_to_string(two).unwrap(), "Two, once more.");
    assert!(
        d.app.msg.contains("deleted the rest · 1 item changed"),
        "{}",
        d.app.msg
    );
}

fn trash_of(root: &std::path::Path) -> std::path::PathBuf {
    root.join(".grimoire/trash")
}

/// Another program puts a file there, as a new one.
fn arrived_again(folder: &std::path::Path, name: &str, text: &str) -> std::path::PathBuf {
    let (new, file) = (folder.join(".arriving"), folder.join(name));
    fs::write(&new, text).unwrap();
    fs::rename(new, &file).unwrap();
    file
}

/// The menu answers the mouse: a click on a row chooses it; and a
/// right-click in the outline opens what can be done with the row under the
/// pointer.
#[test]
fn the_menu_answers_the_mouse() {
    let mut d = Desk::open(book("menu-mouse", true), 120, 40);
    d.key(KeyCode::Esc);
    assert!(d.menu_open());
    d.key(KeyCode::Char('s'));
    let rows = d.rows();
    let y = rows
        .iter()
        .position(|r| r.contains("Look and keyboard"))
        .unwrap() as u16;
    let x = rows[y as usize].find("Look and keyboard").unwrap() as u16;
    d.app.on_click(x, y);
    d.draw();
    assert!(
        d.shows("Look and keyboard")
            && matches!(
                d.app.overlay,
                Overlay::Deck(crate::app::wros::Page::Settings)
            ),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Esc);
    d.key(KeyCode::Esc);
    assert!(matches!(d.app.overlay, Overlay::None));

    // Right-click the second row of the outline.
    d.draw();
    let (x, y) = (d.app.rect_tree.x + 2, d.app.rect_tree.y + 1);
    d.app.on_right_click(x, y);
    d.draw();
    assert_eq!(d.app.sel, d.app.tree_scroll + 1);
    assert!(matches!(
        d.app.overlay,
        Overlay::Bar {
            title: crate::palette::Title::Book,
            open: true,
            ..
        }
    ));
    assert!(d.shows("Rename…"), "{}", d.rows().join("\n"));
}

/// A search across the book changes one match at a time, and after going to
/// a match the same search is there to come back to.
#[test]
fn a_book_search_replaces_one_match_and_keeps_its_place() {
    let root = book("find-one", true);
    let scene = first_scene(&root);
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, format!("{text}Mara saw Mara.\nMara left.\n")).unwrap();
    let mut d = Desk::open(root, 130, 40);
    d.key(KeyCode::Char('/'));
    d.typed("Mara");
    let count = |d: &Desk| match &d.app.overlay {
        Overlay::FindBook { hits, .. } => hits.len(),
        _ => panic!("the search is up"),
    };
    assert_eq!(count(&d), 3);
    // The second match, changed alone.
    d.key(KeyCode::Down);
    d.key(KeyCode::Tab);
    d.typed("Wren");
    d.key(KeyCode::Enter);
    assert_eq!(count(&d), 2, "{}", d.rows().join("\n"));
    assert!(
        fs::read_to_string(&scene)
            .unwrap()
            .contains("Mara saw Wren.\nMara left.")
    );
    // Go to what is now the second match, and come back to the same row.
    d.key(KeyCode::Tab);
    d.key(KeyCode::Enter);
    assert!(matches!(d.app.overlay, Overlay::None));
    assert!(d.app.msg.starts_with("match 2 of 2"), "{}", d.app.msg);
    assert_eq!(d.app.editor.selected_text().as_deref(), Some("Mara"));
    d.app.focus = Focus::Tree;
    d.key(KeyCode::Char('/'));
    match &d.app.overlay {
        Overlay::FindBook {
            query, sel, hits, ..
        } => {
            assert_eq!((query.as_str(), *sel, hits.len()), ("Mara", 1, 2));
        }
        _ => panic!("the search comes back"),
    }
    // Esc ends the search for good, and one undo puts the word back.
    d.key(KeyCode::Esc);
    d.key(KeyCode::Char('/'));
    assert_eq!(count(&d), 0);
    d.key(KeyCode::Esc);
    d.ctrl('z');
    assert!(
        fs::read_to_string(&scene)
            .unwrap()
            .contains("Mara saw Mara.")
    );
}

/// Read aloud goes slower and faster with `-` and `+`, within what a voice
/// can do, and says its pace.
#[test]
fn read_aloud_goes_slower_and_faster() {
    let root = book("voice-speed", true);
    let scene = first_scene(&root);
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(
        &scene,
        format!("{text}The rain had stopped. Oren was late.\n"),
    )
    .unwrap();
    let mut d = Desk::open(root, 130, 40);
    d.app.focus = Focus::Editor;
    d.app.start_reading();
    assert!(matches!(d.app.overlay, Overlay::Reading));
    let speed = |d: &Desk| d.app.reading.as_ref().expect("still reading").speed;
    let was = speed(&d);
    d.key(KeyCode::Char('+'));
    d.key(KeyCode::Char('+'));
    assert!((speed(&d) - (was + 0.2)).abs() < 0.01, "{}", speed(&d));
    assert!(
        d.shows(&format!("{:.1}×", was + 0.2)),
        "{}",
        d.rows().join("\n")
    );
    for _ in 0..40 {
        d.key(KeyCode::Char('-'));
    }
    assert_eq!(speed(&d), 0.5, "never slower than half pace");
    assert!(matches!(d.app.overlay, Overlay::Reading), "and it reads on");
}

/// One scene can be taken back out of a deleted chapter; it used to answer
/// "restore the folder it's in".
#[test]
fn a_scene_comes_back_out_of_a_deleted_chapter() {
    let root = book("restore-nested", true);
    let mut d = Desk::open(root.clone(), 120, 50);
    let trash = grimoire_core::project::trash_dir(&root);
    // The first chapter goes to the Trash, scenes and all.
    let chapter = first_scene(&root).parent().unwrap().to_path_buf();
    d.app.sel = d
        .app
        .visible
        .iter()
        .position(|&i| d.app.project.nodes[i].path == chapter)
        .expect("the first chapter is in the outline");
    d.key(KeyCode::Char('d'));
    d.key(KeyCode::Char('y'));
    assert!(!chapter.exists());
    // Find one of its scenes in the Trash and bring only that back.
    let scene = d
        .app
        .project
        .nodes
        .iter()
        .position(|n| {
            n.kind == grimoire_core::project::Kind::Scene
                && n.path.starts_with(&trash)
                && n.path.parent() != Some(trash.as_path())
        })
        .expect("its scenes went with it");
    let was = d.app.project.nodes[scene].path.clone();
    d.app.reveal(scene);
    d.key(KeyCode::Char('u'));
    assert!(d.app.msg.starts_with("restored"), "{}", d.app.msg);
    assert!(!was.exists(), "it left the Trash");
    let back = d
        .app
        .visible
        .get(d.app.sel)
        .map(|&i| d.app.project.nodes[i].path.clone())
        .expect("the highlight is on it");
    assert!(
        back.starts_with(root.join("manuscript")),
        "{}",
        back.display()
    );
}

/// A word taught by mistake can be taken back: Settings lists every word
/// "Always ignore" added, and `d` removes one.
#[test]
fn a_taught_word_can_be_taken_back() {
    let root = book("taught", true);
    fs::write(
        root.join("dictionary.txt"),
        "# this book's words\nVaelthar\nOren\n",
    )
    .unwrap();
    let mut d = Desk::open(root.clone(), 120, 40);
    d.app.load_speller_now();
    assert!(d.app.speller.as_ref().unwrap().is_correct("Vaelthar"));
    d.key(KeyCode::Esc);
    d.menu(&["Settings", "Writing"]);
    d.choose("Editor");
    d.choose("Words spellcheck was taught…");
    assert!(
        d.shows("Vaelthar") && d.shows("this project"),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Char('d'));
    assert_eq!(
        fs::read_to_string(root.join("dictionary.txt")).unwrap(),
        "# this book's words\nOren\n",
        "only that word goes; the comment stays"
    );
    assert!(!d.app.speller.as_ref().unwrap().is_correct("Vaelthar"));
    assert!(d.app.speller.as_ref().unwrap().is_correct("Oren"));
    let Overlay::Taught { words, .. } = &d.app.overlay else {
        panic!("the list stays up");
    };
    assert_eq!(words, &vec![("Oren".to_string(), true)]);
}

/// With nothing taught yet, the list says how a word gets there, whole: the
/// sentence is wider than the box, so it takes two lines.
#[test]
fn an_empty_taught_list_says_how_words_get_there() {
    let root = book("taught-none", true);
    let _ = fs::remove_file(root.join("dictionary.txt"));
    let mut d = Desk::open(root, 120, 40);
    d.app.open_taught();
    d.draw();
    let Overlay::Taught { words, .. } = &d.app.overlay else {
        panic!("the list is up");
    };
    assert!(words.is_empty(), "{words:?}");
    assert!(
        d.shows("None yet. Always ignore, on a word's spellings,") && d.shows("adds one."),
        "{}",
        d.rows().join("\n")
    );
}

/// `f` on a Template Sheet makes a note that starts as a copy of the form,
/// in the section the form is for; the sheet stays as it was.
#[test]
fn a_template_sheet_fills_in_a_new_note() {
    let root = book("sheet-copy", true);
    let mut d = Desk::open(root.clone(), 130, 50);
    let sheet = d
        .app
        .project
        .nodes
        .iter()
        .position(|n| n.title == "Character Sketch")
        .expect("the starter book has a character sheet");
    let form = d.app.project.nodes[sheet].body.clone();
    assert!(form.contains("## Wants"));
    d.app.reveal(sheet);
    d.draw();
    assert!(d.shows("f fill in a copy"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Char('f'));
    assert!(
        d.shows("NEW NOTE") && d.shows("Characters"),
        "{}",
        d.rows().join("\n")
    );
    d.typed("Mara Venn");
    d.key(KeyCode::Enter);
    let made = d.app.open.expect("the new note opens");
    let note = &d.app.project.nodes[made];
    assert_eq!(note.title, "Mara Venn");
    assert!(
        note.path.starts_with(root.join("characters")),
        "{}",
        note.path.display()
    );
    assert_eq!(d.app.editor.text(), form);
    assert!(fs::read_to_string(&note.path).unwrap().contains("## Wants"));
    // Cancelling leaves no form waiting for the next thing made.
    d.app.reveal(sheet);
    d.key(KeyCode::Char('f'));
    d.key(KeyCode::Esc);
    assert_eq!(d.app.from_sheet, None);
}

/// `c` on the corkboard makes a chapter and asks for its first scene; a
/// chapter with no scenes still shows its heading on the board.
#[test]
fn a_chapter_is_added_from_the_corkboard_and_an_empty_one_still_shows() {
    let mut d = Desk::open(book("cork-chapter", true), 150, 50);
    d.key(KeyCode::Char('b'));
    assert!(matches!(d.app.overlay, Overlay::Cork { .. }));
    assert!(d.shows("c chapter"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Char('c'));
    assert!(d.shows("NEW CHAPTER"), "{}", d.rows().join("\n"));
    d.typed("x");
    for _ in 0..40 {
        d.key(KeyCode::Backspace);
    }
    d.typed("Interlude");
    d.key(KeyCode::Enter);
    // Straight on to its first scene.
    assert!(d.shows("NEW SCENE"), "{}", d.rows().join("\n"));
    d.typed("The Gap");
    d.key(KeyCode::Enter);
    assert!(
        matches!(d.app.overlay, Overlay::Cork { .. }),
        "back on the board"
    );
    assert!(
        d.shows("Interlude") && d.shows("The Gap"),
        "{}",
        d.rows().join("\n")
    );

    // A second one, left without a scene: its heading is there all the same.
    d.key(KeyCode::Char('c'));
    d.typed("x");
    for _ in 0..40 {
        d.key(KeyCode::Backspace);
    }
    d.typed("Coda");
    d.key(KeyCode::Enter);
    d.key(KeyCode::Esc);
    assert!(matches!(d.app.overlay, Overlay::Cork { .. }));
    // (Off the bottom of a short screen, so ask the board itself.)
    let part = grimoire_core::cork::parts(&d.app.project)[0];
    let all = grimoire_core::cork::board_all(&d.app.project, Some(part));
    let shown = grimoire_core::cork::board(&d.app.project, Some(part));
    assert!(all.iter().any(|g| g.title == "Coda" && g.cards.is_empty()));
    assert!(
        !shown.iter().any(|g| g.title == "Coda"),
        "no card to stand on"
    );
}

/// The book's place is one menu row away, and from there the whole book
/// becomes one file, which opens again as a book of its own.
#[test]
fn where_the_book_is_kept_saves_a_copy_that_opens_as_a_book() {
    let dir = std::env::temp_dir().join(format!("grimoire-ui-kept-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let root = dir.join("code").join("My Novel");
    fs::create_dir_all(&root).unwrap();
    project::scaffold(&root).unwrap();
    fs::create_dir_all(root.join(".grimoire")).unwrap();
    fs::write(root.join(".grimoire/progress.toml"), "").unwrap();
    let scene = first_scene(&root);
    let text = fs::read_to_string(&scene).unwrap();
    fs::write(&scene, format!("{text}The rain came sideways.\n")).unwrap();

    let mut d = Desk::open(root.clone(), 130, 44);
    let home = dir.join("Documents");
    d.app.books_home = home.clone();
    d.menu(&["Project", "This project", "Where this project is kept…"]);
    assert!(
        d.shows("WHERE THIS PROJECT IS KEPT"),
        "{}",
        d.rows().join("\n")
    );
    assert!(d.shows("My Novel") && d.shows("A folder of plain text files"));
    assert!(d.shows("No copy has been saved yet") && d.shows("Local to this laptop."));
    assert!(
        d.shows("Move it to your projects folder"),
        "it's kept somewhere else"
    );

    // One key: the whole book as one file.
    d.key(KeyCode::Char('s'));
    let copies: Vec<PathBuf> = fs::read_dir(home.join("Copies"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(d.app.msg.starts_with("saved a copy"), "{}", d.app.msg);
    assert!(d.shows("Last copy saved"), "{}", d.rows().join("\n"));

    let snapshots = &mut d.app.deck.shell.backup.status.snapshots;
    snapshots.push(crate::backup_service::Snapshot {
        id: "ours".into(),
        time: "2026-11-16T12:00:00Z".into(),
        _path: d.app.project.root.display().to_string(),
        project: "My Novel".into(),
        restore_checked_at: String::new(),
        has_profile: false,
    });
    let sync_state = root.join(".grimoire/sync.json");
    fs::write(&sync_state, "{}").unwrap();
    d.draw();
    assert!(d.shows("Synced with Google Drive.") && d.shows("Last backup:"));
    assert!(!d.shows("Last copy saved"));
    fs::remove_file(sync_state).unwrap();

    // Open the archive from the shelf as a project of its own.
    d.key(KeyCode::Esc);
    d.menu(&["File", "Open another project…"]);
    d.choose("Open a copy…");
    crate::dispatch_event(
        &mut d.app,
        Event::Paste(copies[0].display().to_string()),
        &mut d.armed,
    );
    d.draw();
    assert!(d.shows("a copy of a project"), "{}", d.rows().join("\n"));
    d.key(KeyCode::Enter);
    let opened = d.app.project.root.clone();
    assert_eq!(opened, fs::canonicalize(home.join("My Novel")).unwrap());
    assert!(
        fs::read_to_string(first_scene(&opened))
            .unwrap()
            .contains("The rain came sideways.")
    );
    assert!(
        root.join("manuscript").is_dir(),
        "the original is where it was"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A book kept somewhere odd moves in with the others, and the writing
/// carries on in it there. A book started by name goes there to begin with.
#[test]
fn a_book_moves_to_the_books_folder_and_new_ones_start_there() {
    let dir = std::env::temp_dir().join(format!("grimoire-ui-move-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let root = dir.join("code").join("Stray Book");
    fs::create_dir_all(&root).unwrap();
    project::scaffold(&root).unwrap();
    fs::create_dir_all(root.join(".grimoire")).unwrap();
    fs::write(root.join(".grimoire/progress.toml"), "").unwrap();
    let mut d = Desk::open(root.clone(), 130, 44);
    let home = dir.join("Documents");
    d.app.books_home = home.clone();
    let existing = home.join("Stray Book");
    fs::create_dir_all(&existing).unwrap();
    d.app.focus = Focus::Editor;
    d.typed("Words written before the move.");

    d.app.open_kept();
    d.key(KeyCode::Char('m'));
    let now = fs::canonicalize(home.join("Stray Book 2")).unwrap();
    assert_eq!(d.app.project.root, now, "{}", d.app.msg);
    assert_eq!(fs::read_dir(existing).unwrap().count(), 0);
    assert!(!root.exists(), "it's in one place, not two");
    assert!(d.app.msg.starts_with("moved"), "{}", d.app.msg);
    assert!(
        fs::read_to_string(first_scene(&now))
            .unwrap()
            .contains("Words written before the move."),
        "what was typed was saved before it moved"
    );
    // Now it's home, there's nowhere to move it to.
    d.app.books_home = fs::canonicalize(&home).unwrap();
    d.app.open_kept();
    d.draw();
    assert!(!d.shows("Move it to your projects folder"));
    d.key(KeyCode::Esc);

    // A new book, by name alone.
    d.menu(&["File", "New project…"]);
    d.typed("The Long Night");
    assert!(
        // (The slash between them leans the other way on Windows.)
        d.shows("Documents") && d.shows("The Long Night"),
        "{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Enter);
    assert_eq!(
        d.app.project.root,
        fs::canonicalize(home.join("The Long Night")).unwrap()
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_a_copy_waits_for_pending_saves() {
    let root = book("copy-waiting", true);
    let home = tempfile::tempdir().unwrap();
    let mut d = Desk::open(root.clone(), 120, 40);
    let documents = home.path().join("Documents");
    d.app.books_home = documents.clone();
    d.key(KeyCode::Tab);
    d.app.paste("Words waiting to be saved.");
    assert!(
        d.app.project.dirty_count() > 0,
        "the test must have pending prose"
    );
    let scene = first_scene(&root);
    let backed_up = scene.with_extension("kept");
    // A sync client can leave the file temporarily absent during replacement.
    fs::rename(&scene, &backed_up).unwrap();

    d.app.save_copy();

    assert!(
        matches!(d.app.save_state, app::SaveState::Waiting(_)),
        "{}",
        d.app.msg
    );
    assert!(d.app.msg.starts_with("Save is waiting: ") && d.app.msg.ends_with("; copy not made"));
    assert!(!documents.join("Copies").exists());
    assert!(
        fs::read_to_string(recovery::dir(&root).join(scene.strip_prefix(&root).unwrap()))
            .unwrap()
            .contains("Words waiting to be saved.")
    );
}

/// The rule: what the app can do, the help says. Every row of the menu,
/// in every group and both ways a switch can read, is named in the help's
/// "The menu, row by row". A new row without its line there fails here.
#[test]
fn every_menu_row_is_in_the_menu_help() {
    let topic = &crate::help::TOPICS[crate::help::index("menu")];
    let body = topic.body.to_lowercase().replace(['`', '*'], "");
    // A row's name without its key, its state or what it's set to: "Turn
    // spellcheck off" is "spellcheck", "Line width: 72 columns" is "line
    // width", "Corkboard…   (b)" is "corkboard".
    let name = |label: &str| {
        let mut n = label.to_lowercase();
        for cut in ["  ", " (", ": "] {
            if let Some(i) = n.find(cut) {
                n.truncate(i);
            }
        }
        let n = n.trim().trim_end_matches('…');
        let n = n.strip_prefix("turn ").unwrap_or(n);
        let n = n.strip_prefix("leave ").unwrap_or(n);
        let n = n
            .strip_suffix(" off")
            .or(n.strip_suffix(" on"))
            .unwrap_or(n);
        n.to_string()
    };
    use crate::palette::{Side, Title};

    let (root, _, _) = conflicted("menu-help");
    let mut d = Desk::open(root, 120, 40);
    d.app.focus = Focus::Editor;
    d.app.deck.live_session = true;
    d.app.deck.quit_offered = true;
    let mut missing = Vec::new();
    for on in [false, true] {
        d.app.focus_mode = on;
        d.app.echo_on = on;
        d.app.deck.state.current_mut().outline = on;
        d.app.views.secondary_visible = on;
        d.app.commonplace.side_visible = on;
        d.app.history_in_book = on;
        d.app.cloud = on.then_some(grimoire_core::cloud::Client::Dropbox);
        d.app.pair.available = on;
        if on {
            d.app.pair.command(
                crate::app::pair::Command::OpenBeside(crate::app::outline::DeskView::Read),
                crate::app::outline::DeskView::Write,
            );
        } else {
            d.app.pair.saved = None;
            d.app.pair.mode = crate::app::pair::Mode::Solo;
        }
        let rows = Title::ALL
            .into_iter()
            .flat_map(|title| d.app.bar_rows(title))
            .chain(Side::ALL.into_iter().flat_map(|side| d.app.side_rows(side)));
        for row in rows {
            let n = name(&row.label);
            if !body.contains(&n) {
                missing.push(format!("{:?} (looked for {n:?})", row.label));
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "assets/help/27-the-menu.md never names these menu rows: {missing:#?}"
    );
}

/// The same rule for the terminal: every `grimoire <command>` that
/// `grimoire --help` lists is explained somewhere in the help.
#[test]
fn every_command_is_explained_in_the_help() {
    let words: String = crate::help::TOPICS
        .iter()
        .map(|t| t.body)
        .collect::<Vec<_>>()
        .join("\n");
    // Read the advertised commands directly from the CLI usage text.
    let mut commands: Vec<String> = Vec::new();
    for line in include_str!("main.rs").lines() {
        if let Some(usage) = line
            .trim_start()
            .strip_prefix("\"  grimoire ")
            .or_else(|| line.trim_start().strip_prefix("println!(\"  grimoire "))
            && !usage.starts_with(' ')
            && let Some(cmd) = usage.split_ascii_whitespace().next()
            && cmd.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        {
            commands.push(cmd.to_string());
        }
    }
    assert!(
        commands.len() >= 9,
        "the commands weren't found: {commands:?}"
    );
    let missing: Vec<&String> = commands
        .iter()
        .filter(|c| !words.contains(&format!("grimoire {c}")))
        .collect();
    assert!(
        missing.is_empty(),
        "no help topic mentions these commands: {missing:?}"
    );
}

#[test]
fn first_boot_ctrl_k_opens_scene_one_and_disconnect_flushes_unsaved_text() {
    let root = book("wayland-disconnect-save", true);
    let scene = first_scene(&root);
    let mut d = Desk::open(root.clone(), 150, 40);

    // Fresh project starts on Project Format with focus in the tree.
    assert!(
        !d.app.focus.is_editor(),
        "fresh project should start in tree focus"
    );

    // Ctrl-K -> "Scene One" -> Enter opens the first editable scene in the editor.
    d.ctrl('k');
    for ch in "Scene One".chars() {
        d.key(KeyCode::Char(ch));
    }
    d.key(KeyCode::Enter);
    assert!(
        d.app.focus.is_editor(),
        "Ctrl-K selecting Scene One must focus editor"
    );
    assert_eq!(
        d.app.open.map(|i| d.app.project.nodes[i].path.clone()),
        Some(scene.clone()),
        "Scene One should be open"
    );

    let marker = "CRASH_RECOVERY_MARKER_R12";
    for ch in marker.chars() {
        d.key(KeyCode::Char(ch));
    }
    assert!(
        !fs::read_to_string(&scene)
            .unwrap_or_default()
            .contains(marker),
        "marker should still be unsaved before autosave or disconnect"
    );

    // Simulate display disconnect (save_or_rescue).
    if !d.app.try_quit() {
        d.app.rescue();
    }
    assert!(
        fs::read_to_string(&scene)
            .unwrap_or_default()
            .contains(marker),
        "disconnect flush must persist unsaved scene text to disk"
    );
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(target_os = "linux")]
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(target_os = "linux")]
fn write_stored_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let name_bytes = name.as_bytes();
        let crc = crc32(data);
        let size = data.len() as u32;
        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // stored
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);
        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    // End of central directory
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    fs::write(path, out).unwrap();
}

#[cfg(target_os = "linux")]
fn write_test_epub(
    path: &Path,
    title: &str,
    author: &str,
    page_list_items: &str,
    chapters: &[(&str, &str)],
) {
    let container = r#"<?xml version="1.0" encoding="utf-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;

    let mut manifest = String::from(
        r#"<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>"#,
    );
    let mut spine = String::new();
    let mut toc = String::new();
    for (idx, (name, body)) in chapters.iter().enumerate() {
        manifest.push_str(&format!(
            r#"<item id="c{idx}" href="{name}" media-type="application/xhtml+xml"/>"#
        ));
        spine.push_str(&format!(r#"<itemref idref="c{idx}"/>"#));
        let label = if body.contains("<h1>Chapter 3</h1>") {
            "Chapter 3".to_owned()
        } else {
            format!("Section {}", idx + 1)
        };
        toc.push_str(&format!(r#"<li><a href="{name}">{label}</a></li>"#));
    }

    let opf = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:11111111-2222-3333-4444-555555555555</dc:identifier>
    <dc:title>{title}</dc:title>
    <dc:creator>{author}</dc:creator>
    <dc:language>en</dc:language>
    <meta property="dcterms:modified">2026-12-01T00:00:00Z</meta>
  </metadata>
  <manifest>{manifest}</manifest>
  <spine>{spine}</spine>
</package>"#
    );

    let page_list = if page_list_items.is_empty() {
        String::new()
    } else {
        format!(r#"<nav epub:type="page-list"><ol>{page_list_items}</ol></nav>"#)
    };
    let nav = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc"><ol>{toc}</ol></nav>
  {page_list}
</body>
</html>"#
    );

    let mut owned: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".into(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".into(),
            container.as_bytes().to_vec(),
        ),
        ("OEBPS/content.opf".into(), opf.into_bytes()),
        ("OEBPS/nav.xhtml".into(), nav.into_bytes()),
    ];
    for (name, body) in chapters {
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>{body}</body>
</html>"#
        );
        owned.push((format!("OEBPS/{name}"), xhtml.into_bytes()));
    }
    let refs: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    write_stored_zip(path, &refs);
}

#[cfg(target_os = "linux")]
fn open_test_epub_in_read(
    desk: &mut Desk,
    epub_path: &Path,
    title: &str,
    author: &str,
    year: Option<&str>,
    wait_text: &str,
) {
    stage_test_epub_in_read(desk, epub_path, title, author, year);
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    wait_for_epub_text(desk, wait_text);
}

#[cfg(target_os = "linux")]
fn stage_test_epub_in_read(
    desk: &mut Desk,
    epub_path: &Path,
    title: &str,
    author: &str,
    year: Option<&str>,
) {
    desk.press(key_named("Super+2"));
    desk.typed(&format!("n{title}"));
    desk.key(KeyCode::Enter);
    desk.typed(&format!("eauthor = {author}"));
    desk.key(KeyCode::Enter);
    if let Some(y) = year {
        desk.typed(&format!("eyear = {y}"));
        desk.key(KeyCode::Enter);
    }
    desk.key(KeyCode::Char('m'));
    desk.typed(epub_path.to_str().unwrap());
    desk.key(KeyCode::Enter);
    for _ in 0..3_000 {
        desk.app.tick_deck();
        desk.app.tick_import();
        desk.draw();
        if desk.shows("Attach to the selected edition") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(
        desk.shows("Attach to the selected edition"),
        "attach prompt missing: {:?}",
        desk.rows()
    );
}

#[cfg(target_os = "linux")]
fn select_words(desk: &mut Desk, steps: usize) {
    desk.key(KeyCode::Char('v'));
    for _ in 0..steps {
        desk.press(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round4_setup_restore_waits_for_the_epub_review() {
    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("epub-review-screen-change", true), 100, 30);
    desk.app
        .commonplace
        .set_paths(data.path().join("library"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    let epub = data.path().join("tide.epub");
    write_test_epub(
        &epub,
        "Tide",
        "Rao, Mira",
        "",
        &[("ch.xhtml", "<p>Follow the tide.</p>")],
    );
    desk.app
        .pair
        .use_project(&desk.app.project.root, "laptop:1280x800".into());
    stage_test_epub_in_read(&mut desk, &epub, "Tide", "Rao, Mira", None);
    desk.app.pair.available = true;
    desk.app.pair.command(
        app::pair::Command::OpenBeside(app::outline::DeskView::Write),
        app::outline::DeskView::Read,
    );
    let mut surfaces = crate::display::desk::Desk::default();
    surfaces
        .load_project(&mut desk.app, "dock:1920x1080".into())
        .unwrap();
    assert_eq!(desk.app.pair.setup_key, "laptop:1280x800");
    desk.draw();
    assert!(desk.shows("Attach to the selected edition"));
    desk.app.toggle_focus_mode();
    assert_eq!(desk.app.pair.mode, app::pair::Mode::Focus);
    assert!(surfaces.tick_state(&mut desk.app).is_some());
    assert_eq!(desk.app.pair.setup_key, "laptop:1280x800");
    desk.key(KeyCode::Enter);
    assert!(desk.app.msg.contains("EPUB saved"));
    surfaces.tick_state(&mut desk.app);
    assert_eq!(desk.app.pair.setup_key, "dock:1920x1080");
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "Follow the tide.");
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round5_singleton_read_updates_saved_epub_hash() {
    use crate::app::{outline::DeskView, pair};

    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("epub-singleton-hash", true), 100, 30);
    desk.app
        .commonplace
        .set_paths(data.path().join("library"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    desk.app
        .pair
        .use_project(&desk.app.project.root, "laptop:1280x800".into());

    let epub_a = data.path().join("alpha.epub");
    write_test_epub(
        &epub_a,
        "Alpha Book",
        "Author, A",
        "",
        &[("ch.xhtml", "<p>Alpha prose.</p>")],
    );
    let epub_b = data.path().join("beta.epub");
    write_test_epub(
        &epub_b,
        "Beta Book",
        "Author, B",
        "",
        &[("ch.xhtml", "<p>Beta prose.</p>")],
    );

    stage_test_epub_in_read(&mut desk, &epub_a, "Alpha Book", "Author, A", None);
    desk.key(KeyCode::Enter);
    assert!(desk.app.msg.contains("EPUB saved"));
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "Alpha prose.");
    let hash_a = desk.app.paired_epub_hash().unwrap();

    // Open Write beside Read so the layout records EPUB A, then close Write leaving Read singleton.
    desk.app.pair.available = true;
    desk.app
        .pair
        .command(pair::Command::OpenBeside(DeskView::Write), DeskView::Read);
    let mut surfaces = crate::display::desk::Desk::default();
    surfaces.tick_state(&mut desk.app);
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().book.as_deref(),
        Some(hash_a.as_str())
    );
    desk.app.pair.saved.as_mut().unwrap().focus = DeskView::Write;
    desk.app.pair.command(pair::Command::Close, DeskView::Write);
    desk.app.pair.pending = false;
    assert_eq!(desk.app.pair.mode, pair::Mode::Solo);
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().views(),
        [DeskView::Read]
    );

    // Leave EPUB A, import and open EPUB B in the remaining singleton Read view.
    desk.key(KeyCode::Esc);
    stage_test_epub_in_read(&mut desk, &epub_b, "Beta Book", "Author, B", None);
    desk.key(KeyCode::Enter);
    assert!(desk.app.msg.contains("EPUB saved"));
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "Beta prose.");
    let hash_b = desk.app.paired_epub_hash().unwrap();
    assert_ne!(hash_a, hash_b);

    surfaces.tick_state(&mut desk.app);
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().book.as_deref(),
        Some(hash_b.as_str())
    );
    assert!(desk.app.pair.book_save_pending);
    assert!(!desk.app.pair.pending);
    desk.app.pair.confirmation().unwrap();
    let mut reopened = pair::State::default();
    reopened.set_record_dir(desk.root.join(".grimoire/desk-fixture/profile"));
    reopened.use_project(&desk.app.project.root, "laptop:1280x800".into());
    assert_eq!(reopened.saved.as_ref(), desk.app.pair.saved.as_ref());

    // A temporary Solo switch over a hidden multi-view layout must not overwrite its saved book.
    let mut hidden = pair::Layout::pair(DeskView::Write, DeskView::Read);
    hidden.book = Some(hash_a.clone());
    desk.app.pair.saved = Some(hidden);
    desk.app.pair.mode = pair::Mode::Solo;
    desk.app.pair.pending = false;
    surfaces.tick_state(&mut desk.app);
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().book.as_deref(),
        Some(hash_a.as_str())
    );
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round5_setup_restore_waits_for_epub_correct_dialog() {
    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("epub-correct-screen-change", true), 100, 30);
    let library = data.path().join("library");
    desk.app
        .commonplace
        .set_paths(library.clone(), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    let epub = data.path().join("harbor.epub");
    write_test_epub(
        &epub,
        "Harbor",
        "Rao, Mira",
        "",
        &[("ch.xhtml", "<p>Harbor waves.</p>")],
    );
    desk.app
        .pair
        .use_project(&desk.app.project.root, "laptop:1280x800".into());
    stage_test_epub_in_read(&mut desk, &epub, "Harbor", "Rao, Mira", None);
    desk.key(KeyCode::Enter);
    assert!(desk.app.msg.contains("EPUB saved"));

    // Edit edition details to trigger the Correct EPUB confirmation dialog.
    desk.key(KeyCode::Char('e'));
    desk.typed("title=Harbor Revised");
    desk.key(KeyCode::Enter);
    desk.draw();
    assert!(desk.shows("Save edition details and rename EPUBs?"));

    let mut surfaces = crate::display::desk::Desk::default();
    assert!(
        !surfaces
            .load_project(&mut desk.app, "dock:1920x1080".into())
            .unwrap()
    );
    assert_eq!(desk.app.pair.setup_key, "laptop:1280x800");
    desk.draw();
    assert!(desk.shows("Save edition details and rename EPUBs?"));
    assert!(desk.shows("Harbor_Revised.epub"));
    assert!(library.join("Books/Rao_Mira/Harbor.epub").is_file());
    desk.key(KeyCode::Enter);
    assert!(library.join("Books/Rao_Mira/Harbor_Revised.epub").is_file());
    surfaces.tick_state(&mut desk.app);
    assert_eq!(desk.app.pair.setup_key, "dock:1920x1080");
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round5_replayed_close_preserves_epub_search() {
    use crate::app::{outline::DeskView, pair};

    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("epub-search-screen-edit", true), 100, 30);
    desk.app
        .commonplace
        .set_paths(data.path().join("library"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    let epub = data.path().join("harbor.epub");
    write_test_epub(
        &epub,
        "Harbor",
        "Rao, Mira",
        "",
        &[("ch.xhtml", "<p>Harbor waves.</p>")],
    );
    open_test_epub_in_read(
        &mut desk,
        &epub,
        "Harbor",
        "Rao, Mira",
        None,
        "Harbor waves.",
    );
    desk.app.pair.available = true;
    desk.app
        .pair
        .command(pair::Command::OpenBeside(DeskView::Write), DeskView::Read);
    let layout = desk.app.pair.saved.clone().unwrap();
    desk.app.pair.check_screens_before_edit = true;
    desk.app.pair_command(pair::Command::Close);
    let edit = desk.app.pair.edits_waiting_for_screens.pop().unwrap();
    desk.ctrl('f');
    assert!(desk.shows("Find in book"));

    desk.app
        .apply_screen_edit(edit.command, edit.view, &edit.setup);
    assert_eq!(desk.app.pair.saved.as_ref(), Some(&layout));
    assert_eq!(desk.app.desk_view, DeskView::Read);
    desk.typed("tidegate");
    assert!(desk.shows("tidegate"));
    assert!(desk.app.pair_modal());
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round6_setup_restore_waits_for_epub_bookmark_label() {
    check_desk_setup_waits_for_reader_panel(true);
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round6_setup_restore_waits_for_epub_search() {
    check_desk_setup_waits_for_reader_panel(false);
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round7_reader_panels_use_distinct_projects() {
    assert_ne!(reader_panel_project(true), reader_panel_project(false));
}

#[cfg(target_os = "linux")]
fn reader_panel_project(bookmark: bool) -> &'static str {
    if bookmark {
        "epub-bookmark-screen-change"
    } else {
        "epub-search-screen-change"
    }
}

#[cfg(target_os = "linux")]
fn check_desk_setup_waits_for_reader_panel(bookmark: bool) {
    use crate::app::{outline::DeskView, pair};

    let (_data, mut desk) = open_epub_for_desk_round6(reader_panel_project(bookmark));
    let hash = desk.app.paired_epub_hash().unwrap();
    let dock = pair::Layout::pair(DeskView::Write, DeskView::Study);
    desk.app
        .pair
        .use_project(&desk.app.project.root, "dock:1920x1080".into());
    desk.app.pair.saved = Some(dock.clone());
    desk.app.pair.confirmation().unwrap();
    desk.app
        .pair
        .use_project(&desk.app.project.root, "laptop:1280x800".into());
    let mut laptop = pair::Layout::pair(DeskView::Read, DeskView::Write);
    laptop.book = Some(hash.clone());
    desk.app.pair.saved = Some(laptop.clone());
    desk.app.pair.mode = pair::Mode::Pair;
    desk.app.pair.confirmation().unwrap();
    let (panel, input) = if bookmark {
        desk.key(KeyCode::Char('B'));
        desk.key(KeyCode::Home);
        ("Add bookmark", "Tidegate")
    } else {
        desk.ctrl('f');
        ("Find in book", "Harbor waves")
    };
    desk.typed(input);
    assert!(desk.shows(panel));
    assert!(desk.shows(input));

    let mut surfaces = crate::display::desk::Desk::default();
    assert!(
        !surfaces
            .load_project(&mut desk.app, "dock:1920x1080".into())
            .unwrap()
    );
    surfaces.tick_state(&mut desk.app);
    assert_eq!(desk.app.pair.setup_key, "laptop:1280x800");
    assert_eq!(desk.app.pair.saved.as_ref(), Some(&laptop));
    assert_eq!(desk.app.paired_epub_hash(), Some(hash));
    desk.draw();
    assert!(desk.shows(panel));
    assert!(desk.shows(input));

    desk.key(KeyCode::Enter);
    if bookmark {
        assert!(desk.app.msg.contains("Bookmark saved"));
    } else {
        // The query was submitted, and the results panel is still open.
        assert!(desk.shows(panel));
        desk.key(KeyCode::Esc);
    }
    surfaces.tick_state(&mut desk.app);
    assert_eq!(desk.app.pair.setup_key, "dock:1920x1080");
    assert_eq!(desk.app.pair.saved.as_ref(), Some(&dock));
    assert!(desk.app.paired_epub_hash().is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round6_explicit_epub_close_clears_read_singleton_hash() {
    use crate::app::{outline::DeskView, pair};

    let (_data, mut desk) = open_epub_for_desk_round6("epub-close-singleton");
    let mut saved = pair::Layout::pair(DeskView::Write, DeskView::Read);
    saved.book = desk.app.paired_epub_hash();
    desk.app.pair.saved = Some(saved);
    desk.app.pair.mode = pair::Mode::Pair;
    desk.app.pair.command(pair::Command::Close, DeskView::Write);
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().views(),
        [DeskView::Read]
    );
    desk.app.pair.confirmation().unwrap();
    let hash = desk.app.paired_epub_hash().unwrap();

    desk.key(KeyCode::Esc);
    assert!(desk.app.paired_epub_hash().is_none());
    assert!(desk.app.pair.saved.as_ref().unwrap().book.is_none());
    assert!(desk.app.pair.book_save_pending);
    assert!(!desk.app.pair.pending);
    // Saving the confirmed setup records the explicit close.
    desk.app.pair.confirmation().unwrap();
    let mut reopened = pair::State::default();
    reopened.set_record_dir(desk.root.join(".grimoire/desk-fixture/profile"));
    reopened.use_project(&desk.app.project.root, "laptop:1280x800".into());
    assert!(reopened.saved.unwrap().book.is_none());
    desk.app.restore_paired_epub(Some(&hash));
    wait_for_epub_text(&mut desk, "Harbor waves.");
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round6_explicit_epub_close_updates_only_the_visible_arrangement() {
    use crate::app::{outline::DeskView, pair};

    let (_data, mut desk) = open_epub_for_desk_round6("epub-close-pair");
    let hash = desk.app.paired_epub_hash().unwrap();
    let mut saved = pair::Layout::pair(DeskView::Read, DeskView::Write);
    saved.book = Some(hash.clone());
    desk.app.pair.saved = Some(saved.clone());
    desk.app.pair.mode = pair::Mode::Solo;
    desk.key(KeyCode::Esc);
    assert!(desk.app.paired_epub_hash().is_none());
    assert_eq!(desk.app.pair.saved.as_ref(), Some(&saved));

    // An unavailable saved EPUB is also absent from the live reader.
    let unavailable = "f".repeat(64);
    desk.app.pair.saved.as_mut().unwrap().book = Some(unavailable.clone());
    desk.app.pair.mode = pair::Mode::Pair;
    desk.app.restore_paired_epub(Some(&unavailable));
    assert!(desk.app.paired_epub_hash().is_none());
    let mut surfaces = crate::display::desk::Desk::default();
    surfaces.tick_state(&mut desk.app);
    assert_eq!(
        desk.app.pair.saved.as_ref().unwrap().book.as_deref(),
        Some(unavailable.as_str())
    );

    desk.app.pair.saved = Some(saved);
    desk.app.restore_paired_epub(Some(&hash));
    wait_for_epub_text(&mut desk, "Harbor waves.");
    desk.key(KeyCode::Esc);
    assert!(desk.app.paired_epub_hash().is_none());
    assert!(desk.app.pair.saved.as_ref().unwrap().book.is_none());
    assert!(desk.app.pair.book_save_pending);
    desk.app.pair.confirmation().unwrap();
    let mut reopened = pair::State::default();
    reopened.set_record_dir(desk.root.join(".grimoire/desk-fixture/profile"));
    reopened.use_project(&desk.app.project.root, "laptop:1280x800".into());
    assert!(reopened.saved.unwrap().book.is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn r4_app_desk_navigation_keeps_reader_notice() {
    use crate::app::{outline::DeskView, pair};

    if !shelf_home("r4_app_desk_navigation_keeps_reader_notice") {
        return;
    }
    let mut desk = review_desk();
    desk.app.pair.available = true;
    let mut layout = pair::Layout::pair(DeskView::Write, DeskView::Read);
    layout.book = Some("0".repeat(64));
    desk.app.pair.saved = Some(layout);
    assert_eq!(
        desk.app.pair.take_to_desk(1, DeskView::Read).unwrap(),
        Some(DeskView::Read)
    );
    assert_eq!(
        desk.app.pair.go_to_desk(0, DeskView::Read).unwrap(),
        Some(DeskView::Write)
    );
    desk.app.switch_desk_view(DeskView::Read);
    assert_eq!(desk.app.desk_view, DeskView::Read);
    assert!(
        desk.app.msg.contains("from the saved pair is missing"),
        "{}",
        desk.app.msg
    );
}

#[cfg(target_os = "linux")]
fn open_epub_for_desk_round6(project: &str) -> (tempfile::TempDir, Desk) {
    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book(project, true), 100, 30);
    desk.app
        .commonplace
        .set_paths(data.path().join("library"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    desk.app
        .pair
        .use_project(&desk.app.project.root, "laptop:1280x800".into());
    let epub = data.path().join("harbor.epub");
    write_test_epub(
        &epub,
        "Harbor",
        "Rao, Mira",
        "",
        &[("ch.xhtml", "<p>Harbor waves.</p>")],
    );
    open_test_epub_in_read(
        &mut desk,
        &epub,
        "Harbor",
        "Rao, Mira",
        None,
        "Harbor waves.",
    );
    desk.app.pair.available = true;
    (data, desk)
}

#[cfg(target_os = "linux")]
#[test]
fn desk_round3_setup_with_no_saved_epub_leaves_read_empty() {
    use crate::app::{outline::DeskView, pair::Layout};
    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("epub-screen-setup", true), 100, 30);
    desk.app
        .commonplace
        .set_paths(data.path().join("library"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    let epub = data.path().join("tide.epub");
    write_test_epub(
        &epub,
        "Tide",
        "Rao, Mira",
        "",
        &[("ch.xhtml", "<p>Follow the tide.</p>")],
    );
    open_test_epub_in_read(
        &mut desk,
        &epub,
        "Tide",
        "Rao, Mira",
        None,
        "Follow the tide.",
    );
    let hash = desk.app.paired_epub_hash().unwrap();
    let mut layout = Layout::pair(DeskView::Write, DeskView::Read);
    crate::display::desk::restore_saved_layout(&mut desk.app, &layout);
    assert_eq!(desk.app.paired_epub_hash(), None);
    layout.book = Some(hash.clone());
    crate::display::desk::restore_saved_layout(&mut desk.app, &layout);
    assert_eq!(desk.app.paired_epub_hash(), Some(hash));
}

#[cfg(target_os = "linux")]
#[test]
fn epub_stays_open_when_closing_cannot_save_a_bookmark() {
    use crate::app::{outline::DeskView, pair};

    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("epub-save-on-close", true), 100, 30);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    let profile = data.path().join("profile");
    fs::write(&profile, "file in place of a directory").unwrap();
    desk.app.commonplace.set_epub_data_dir(profile.clone());
    let epub = data.path().join("tide.epub");
    write_test_epub(
        &epub,
        "Tide",
        "Rao, Mira",
        "",
        &[("ch.xhtml", "<p>Follow the tide.</p>")],
    );
    open_test_epub_in_read(
        &mut desk,
        &epub,
        "Tide",
        "Rao, Mira",
        None,
        "Follow the tide.",
    );
    let mut layout = pair::Layout::pair(DeskView::Write, DeskView::Read);
    layout.book = desk.app.paired_epub_hash();
    desk.app.pair.saved = Some(layout.clone());
    desk.app.pair.mode = pair::Mode::Pair;
    desk.keys(&[KeyCode::Char('B'), KeyCode::Enter]);
    assert!(desk.app.msg.contains("Could not save reading places"));
    desk.key(KeyCode::Esc);
    assert!(desk.app.epub_book_open());
    assert!(desk.app.msg.contains("Could not save reading places"));
    assert_eq!(desk.app.pair.saved.as_ref(), Some(&layout));
    fs::remove_file(profile).unwrap();
    desk.key(KeyCode::Esc);
    assert!(!desk.app.epub_book_open());
    assert!(desk.app.pair.saved.as_ref().unwrap().book.is_none());
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "Follow the tide.");
    desk.key(KeyCode::Char('b'));
    assert!(desk.shows("Follow the tide."));
}

#[cfg(target_os = "linux")]
fn wait_for_epub_layout(desk: &mut Desk, measure: usize) {
    for _ in 0..3_000 {
        desk.app.tick_deck();
        desk.draw();
        if !desk.app.epub_is_loading() && desk.app.epub_layout_measure() == Some(measure) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!(
        "EPUB layout did not settle at measure {measure}: {:?}",
        desk.rows()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn epub_scroll_during_width_reflow_lands_at_the_scrolled_place() {
    let data = tempfile::tempdir().unwrap();
    let mut desk = Desk::open(book("epub-scroll-reflow", true), 120, 35);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    let epub_path = data.path().join("tide.epub");
    let body: String = (1..=150)
        .map(|i| format!("<p>Passage {i:03} marks the tide.</p>"))
        .collect();
    write_test_epub(
        &epub_path,
        "Tide Table",
        "Rao, Mira",
        "",
        &[("ch1.xhtml", &body)],
    );
    open_test_epub_in_read(
        &mut desk,
        &epub_path,
        "Tide Table",
        "Rao, Mira",
        None,
        "Passage 001",
    );

    desk.term.backend_mut().resize(70, 35);
    desk.draw();
    assert!(desk.app.epub_is_loading());
    desk.key(KeyCode::PageDown);
    desk.key(KeyCode::Down);
    assert!(desk.app.epub_is_loading());
    wait_for_epub_layout(&mut desk, 68);
    assert!(!desk.shows("Passage 001"));
    let during_reflow = desk.rows();

    desk.key(KeyCode::Up);
    desk.key(KeyCode::PageUp);
    assert!(desk.shows("Passage 001"));
    desk.key(KeyCode::PageDown);
    desk.key(KeyCode::Down);
    assert_eq!(desk.rows(), during_reflow);
}

#[cfg(target_os = "linux")]
#[test]
fn epub_quote_crosses_a_window_and_exports_after_the_media_is_deleted() {
    use grimoire_core::export::{ExportOptions, Scope, export};

    let data = tempfile::tempdir().unwrap();
    let library = data.path().join("Commonplace");
    let project = book("epub-quote-window", true);
    fs::write(first_scene(&project), "---\ntitle: Essay\n---\n\n").unwrap();
    let mut desk = Desk::open(project.clone(), 120, 35);
    desk.app
        .commonplace
        .set_paths(library.clone(), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    let epub_path = data.path().join("tide.epub");
    let mut body = String::from("<h1>Chapter 3</h1>");
    for i in 1..=150 {
        body.push_str(&format!("<p>Passage {i:03} marks the tide.</p>"));
    }
    write_test_epub(
        &epub_path,
        "Tide Table",
        "Rao, Mira",
        "",
        &[("ch3.xhtml", &body)],
    );
    desk.key(KeyCode::Tab);
    open_test_epub_in_read(
        &mut desk,
        &epub_path,
        "Tide Table",
        "Rao, Mira",
        Some("2019"),
        "Passage 001",
    );

    desk.key(KeyCode::Char('v'));
    let first = 36;
    for _ in 0..first {
        desk.key(KeyCode::Down);
    }
    assert!(!desk.app.epub_is_loading());
    let mut end = first;
    while end < 100 && !desk.app.epub_is_loading() {
        desk.press(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
        end += 1;
    }
    assert!(
        desk.app.epub_is_loading(),
        "selection must request the next window"
    );
    for _ in 0..2 {
        desk.press(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
        end += 1;
    }
    desk.key(KeyCode::Char('q'));
    assert!(!desk.shows("Quote into draft…"));
    wait_for_epub_layout(&mut desk, 76);

    let first_text = format!("Passage {first:03} marks the tide.");
    let last_text = format!("Passage {:03} marks the tide.", end - 1);
    assert!(
        desk.rows()
            .iter()
            .any(|row| row.contains("Source: ") && row.contains("Tide Table"))
    );
    let preview_source = |desk: &Desk| {
        desk.rows()
            .iter()
            .find_map(|row| {
                let (_, source) = row.split_once("Source: ")?;
                let (record, _) = source.split_once(" · ")?;
                Some(record.to_owned())
            })
            .unwrap_or_else(|| panic!("preview must show the source key: {:?}", desk.rows()))
    };
    let source = preview_source(&desk);
    assert!(desk.shows(&first_text));
    assert!(desk.shows("Value: [3]"));
    for _ in 0..15 {
        desk.key(KeyCode::PageDown);
    }
    assert!(desk.shows(&last_text));

    desk.term.backend_mut().resize(70, 35);
    desk.draw();
    assert!(desk.app.epub_is_loading());
    wait_for_epub_layout(&mut desk, 68);
    assert_eq!(preview_source(&desk), source);
    for _ in 0..15 {
        desk.key(KeyCode::PageDown);
    }
    assert!(desk.shows(&last_text));
    for _ in 0..15 {
        desk.key(KeyCode::PageUp);
    }
    assert!(desk.shows(&first_text));
    assert!(desk.shows("Value: [3]"));
    desk.key(KeyCode::Enter);
    assert!(!matches!(desk.app.overlay, Overlay::ProjectSources(_)));
    desk.press(key_named("Super+1"));
    let inserted = desk.app.editor.text();
    for i in first..end {
        assert!(inserted.contains(&format!("Passage {i:03} marks the tide.")));
    }
    assert!(!inserted.contains(&format!("Passage {end:03}")));
    desk.ctrl('z');
    assert!(desk.app.editor.text().trim().is_empty());
    desk.ctrl('y');
    assert_eq!(desk.app.editor.text(), inserted);
    desk.ctrl('s');
    assert!(
        fs::read_to_string(first_scene(&project))
            .unwrap()
            .contains(&last_text)
    );
    assert!(desk.app.try_quit());

    fs::remove_file(epub_path).unwrap();
    fs::remove_file(library.join("Books/Rao_Mira/Tide_Table.epub")).unwrap();
    let backups: Vec<_> = fs::read_dir(library.join("files"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(backups.len(), 1);
    fs::remove_file(&backups[0]).unwrap();

    let mut reopened = Desk::open(project, 120, 35);
    assert_eq!(reopened.app.editor.text().trim(), inserted.trim());
    reopened.app.project.meta.export_profile = "mla-9".into();
    reopened.app.project.meta.mla = grimoire_core::project::MlaDetails {
        name: "A. Writer".into(),
        surname: "Writer".into(),
        instructor: "Prof. Gray".into(),
        course: "Literature".into(),
        date: "9 December 2026".into(),
    };
    let report = export(
        &reopened.app.project,
        &ExportOptions {
            docx: true,
            pdf: false,
            epub: false,
            markdown: false,
            paperback: false,
            paperback_pdf: false,
            trim: None,
            parts: None,
            scope: Scope::Whole,
        },
    )
    .unwrap();
    let word = grimoire_core::import::read(&report.files[0]).unwrap();
    let word_text = word
        .shape
        .parts
        .iter()
        .flat_map(|part| &part.chapters)
        .flat_map(|chapter| &chapter.scenes)
        .map(|scene| scene.body.as_str());
    let word = std::iter::once(word.before.as_str())
        .chain(word_text)
        .collect::<Vec<_>>()
        .join("\n");
    let (typst, pdf) = report.mla_document.unwrap();
    // Typst writes each styled run as its own `#text(..., "run")`. Join the runs' text so a
    // citation split across runs reads as it prints.
    let typst_text = typst
        .split("#text(")
        .skip(1)
        .filter_map(|run| {
            // The run's text follows its last named argument: `weight:"regular","text")`.
            let start = run.find("\",\"")? + 3;
            let end = start + run[start..].find("\")")?;
            Some(&run[start..end])
        })
        .collect::<String>();
    for (format, text) in [("Word", &word), ("Typst", &typst_text)] {
        for expected in [&first_text, &last_text, "(Rao, ch. 3)", "Tide Table"] {
            assert!(
                text.contains(expected),
                "missing {expected:?} from {format}: {text}"
            );
        }
    }
    if grimoire_core::pdf::has_typst() {
        grimoire_core::pdf::typst(&typst, &Default::default(), &pdf).unwrap();
        assert!(fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
        match std::process::Command::new("pdftotext")
            .arg(&pdf)
            .arg("-")
            .output()
        {
            Ok(output) => {
                assert!(output.status.success());
                let text = String::from_utf8(output.stdout).unwrap();
                for expected in [&first_text, &last_text, "(Rao, ch. 3)", "Tide Table"] {
                    assert!(text.contains(expected), "missing {expected:?} from PDF");
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("could not read the exported PDF: {error}"),
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn epub_quote_without_write_target_keeps_selection_and_prompts_writer() {
    let data = tempfile::tempdir().unwrap();
    let project = book("epub-quote-no-target", true);
    let mut desk = Desk::open(project, 100, 28);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));

    let epub_path = data.path().join("estuary.epub");
    write_test_epub(
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        "",
        &[("ch1.xhtml", "<p>The tide turned along the bank.</p>")],
    );
    // Focus stays on Binder (never put cursor in Write editor).
    assert!(!desk.app.focus.is_editor());
    open_test_epub_in_read(
        &mut desk,
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        Some("2019"),
        "The tide turned",
    );

    // Without selection, footer does not show Quote into draft and q does not open it.
    assert!(!desk.app.epub_has_selection());
    desk.key(KeyCode::Char('q'));
    assert!(!matches!(desk.app.overlay, Overlay::ProjectSources(_)));

    // Select words, press q -> tells writer to put cursor in Write first and keeps selection.
    select_words(&mut desk, 8);
    assert!(desk.app.epub_has_selection());
    assert!(desk.shows("q Quote into draft"));
    desk.key(KeyCode::Char('q'));
    assert!(
        desk.app.msg.contains("Put the cursor in Write first"),
        "unexpected msg: {}",
        desk.app.msg
    );
    assert!(
        desk.app.epub_has_selection(),
        "selection must stay after missing Write target"
    );
    assert!(!matches!(desk.app.overlay, Overlay::ProjectSources(_)));
}

#[cfg(target_os = "linux")]
#[test]
fn epub_quote_covers_locators_preview_edits_undo_and_mla_export() {
    use grimoire_core::export::{ExportOptions, Scope, export};

    let data = tempfile::tempdir().unwrap();
    let project = book("epub-quote-full", true);
    fs::write(first_scene(&project), "---\ntitle: Essay\n---\n\n").unwrap();
    let mut desk = Desk::open(project.clone(), 120, 35);
    desk.app.project.meta.export_profile = "mla-9".into();
    desk.app.project.meta.mla = grimoire_core::project::MlaDetails {
        name: "A. Writer".into(),
        surname: "Writer".into(),
        instructor: "Prof. Gray".into(),
        course: "Literature".into(),
        date: "9 December 2026".into(),
    };
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));

    let epub_path = data.path().join("estuary.epub");
    let page_list = r##"
        <li><a href="ch1.xhtml#p42">42</a></li>
        <li><a href="ch1.xhtml#p43">43</a></li>
        <li><a href="ch2.xhtml#palpha">α′</a></li>
    "##;
    let ch1 = r##"<p><span epub:type="pagebreak" id="p42" title="42"></span>The <em>tide</em><a epub:type="noteref" href="#n1">1</a> turned.</p><p><span epub:type="pagebreak" id="p43" title="43"></span>Quiet water.</p><aside epub:type="footnote" id="n1"><p>Note text.</p></aside>"##;
    let ch2 = r#"<p><span epub:type="pagebreak" id="palpha" title="α′"></span>Literal label passage.</p>"#;
    let ch3 = r#"<h1>Chapter 3</h1><p>No printed pages here.</p>"#;
    let ch4 = r#"<p>Plain unnumbered passage.</p>"#;
    write_test_epub(
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        page_list,
        &[
            ("ch1.xhtml", ch1),
            ("ch2.xhtml", ch2),
            ("ch3.xhtml", ch3),
            ("ch4.xhtml", ch4),
        ],
    );

    // Put cursor in Write first.
    desk.key(KeyCode::Tab);
    assert!(desk.app.focus.is_editor());

    open_test_epub_in_read(
        &mut desk,
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        Some("2019"),
        "The tide",
    );

    // 1. Single printed page (42) + 80x24 and 120x35 preview render + help_context + edit/clear.
    select_words(&mut desk, 15);
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    assert_eq!(desk.app.help_context(), "read-an-epub");
    assert!(desk.shows("Printed page"));
    assert!(desk.shows("42"));
    assert!(desk.shows("Along the Estuary"));

    // Verify rendering at 80x24 and 120x35.
    desk.term.backend_mut().resize(80, 24);
    desk.draw();
    assert!(desk.shows("Quote into draft…"));
    desk.term.backend_mut().resize(120, 35);
    desk.draw();
    assert!(desk.shows("Quote into draft…"));

    // Navigate to Locator value (field 2), edit to "42-43", clear it, restore "42".
    desk.key(KeyCode::Tab); // field 1: Locator kind
    desk.key(KeyCode::Tab); // field 2: Locator value
    desk.typed("-43");
    assert!(desk.shows("42-43"));
    for _ in 0..5 {
        desk.key(KeyCode::Backspace);
    }
    desk.app.paste(&"1".repeat(63));
    desk.key(KeyCode::Char('é'));
    assert!(desk.shows("Keep the locator within 64 UTF-8 bytes."));
    desk.app.paste("2");
    desk.draw();
    assert!(!desk.shows("Keep the locator within 64 UTF-8 bytes."));
    desk.app.paste("3");
    desk.draw();
    assert!(desk.shows("Keep the locator within 64 UTF-8 bytes."));
    desk.key(KeyCode::Delete);
    desk.typed("42");
    // Toggle Author named in my sentence on and back off.
    desk.key(KeyCode::Tab); // field 3: Author named in my sentence
    assert!(desk.shows("Space tick or untick"));
    desk.key(KeyCode::Char(' '));
    assert!(desk.shows("[x] Author named in my sentence"));
    desk.key(KeyCode::Char(' '));
    assert!(desk.shows("[ ] Author named in my sentence"));

    // Confirm quote into draft.
    desk.key(KeyCode::Enter);
    assert!(!matches!(desk.app.overlay, Overlay::ProjectSources(_)));
    let sources_json = fs::read_to_string(project.join("sources.json")).unwrap();
    assert!(sources_json.contains("Along the Estuary"));
    let draft_after_first = desk.app.editor.text();
    assert!(
        draft_after_first.contains("\"The *tide* turned\"") && draft_after_first.contains("p. 42]"),
        "unexpected draft: {draft_after_first}"
    );
    assert!(!draft_after_first.contains("[1]"), "note ref leaked");

    // ONE Undo removes quote + citation marker while keeping the accepted source in sources.json!
    desk.press(key_named("Super+1"));
    desk.ctrl('z');
    assert_eq!(
        desk.app.editor.text().trim(),
        "",
        "one Undo should remove entire quote and citation: {:?}",
        desk.app.editor.text()
    );
    assert!(
        fs::read_to_string(project.join("sources.json"))
            .unwrap()
            .contains("Along the Estuary"),
        "source record must stay in sources.json after Undo"
    );

    // Re-insert page 42 quote, then check range (42–43), literal label (α′), chapter (3), and none.
    desk.press(key_named("Super+2"));
    select_words(&mut desk, 15);
    desk.key(KeyCode::Char('q'));
    desk.key(KeyCode::Enter);

    // Page range 42–43 (select across paragraph 1 and paragraph 2 in ch1).
    desk.key(KeyCode::Char('v'));
    desk.press(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    desk.press(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    desk.press(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Printed page"));
    assert!(
        desk.shows("42–43") || desk.shows("42-43"),
        "expected page range 42-43: {:?}",
        desk.rows()
    );
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc); // clear selection

    // Next spine item: literal printed label α′.
    desk.key(KeyCode::Char(']'));
    wait_for_epub_text(&mut desk, "Literal label passage");
    select_words(&mut desk, 10);
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Printed page"));
    assert!(
        desk.shows("α′"),
        "expected literal label α′: {:?}",
        desk.rows()
    );
    desk.key(KeyCode::Esc);
    desk.key(KeyCode::Esc);

    // Next spine item in the page-listed book: no printed pages -> No locator (does not invent chapter).
    desk.key(KeyCode::Char(']'));
    wait_for_epub_text(&mut desk, "No printed pages here");
    desk.key(KeyCode::Char('v'));
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Down);
    for _ in 0..10 {
        desk.press(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    }
    desk.key(KeyCode::Char('q'));
    assert!(
        desk.shows("No locator"),
        "expected No locator: {:?}",
        desk.rows()
    );
    desk.key(KeyCode::Enter);

    // Close the page-listed book and open a chapter-only EPUB (no page-list) -> Chapter 3.
    desk.key(KeyCode::Esc); // leave book back to edition list
    desk.key(KeyCode::Esc); // back to works list
    let ch_epub = data.path().join("chapters.epub");
    write_test_epub(
        &ch_epub,
        "Estuary Chapters",
        "Sen, Tara",
        "",
        &[(
            "ch3.xhtml",
            "<h1>Chapter 3</h1><p>Chapter numbered passage.</p>",
        )],
    );
    open_test_epub_in_read(
        &mut desk,
        &ch_epub,
        "Estuary Chapters",
        "Sen, Tara",
        Some("2020"),
        "Chapter numbered passage",
    );
    desk.key(KeyCode::Char('v'));
    desk.key(KeyCode::Down);
    desk.key(KeyCode::Down);
    for _ in 0..10 {
        desk.press(KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    }
    desk.key(KeyCode::Char('q'));
    assert!(
        desk.shows("Locator: [Chapter]"),
        "expected Chapter locator: {:?}",
        desk.rows()
    );
    assert!(
        desk.shows("Value: [3]"),
        "expected chapter 3: {:?}",
        desk.rows()
    );
    desk.key(KeyCode::Enter);

    // Export as MLA 9 and assert (Rao 42), (Rao, ch. 3), and (Rao).
    let report = export(
        &desk.app.project,
        &ExportOptions {
            docx: true,
            pdf: false,
            epub: false,
            markdown: false,
            paperback: false,
            paperback_pdf: false,
            trim: None,
            parts: None,
            scope: Scope::Whole,
        },
    )
    .unwrap();
    let (typst, _) = report.mla_document.expect("mla typst output");
    // Extract plain text from Typst #text(...) calls.
    let mut plain = String::new();
    let mut rest = typst.as_str();
    while let Some(i) = rest.find("#text(") {
        rest = &rest[i + 6..];
        let mut depth = 1usize;
        let mut pos = 0usize;
        let mut in_str = false;
        let mut esc = false;
        let mut last_lit: Option<String> = None;
        let mut cur = String::new();
        while pos < rest.len() && depth > 0 {
            let ch = rest[pos..].chars().next().unwrap();
            if in_str {
                if esc {
                    cur.push(ch);
                    esc = false;
                } else if ch == '\\' {
                    esc = true;
                } else if ch == '"' {
                    in_str = false;
                    last_lit = Some(std::mem::take(&mut cur));
                } else {
                    cur.push(ch);
                }
            } else {
                match ch {
                    '"' => in_str = true,
                    '(' => depth += 1,
                    ')' => depth -= 1,
                    _ => {}
                }
            }
            pos += ch.len_utf8();
        }
        if let Some(lit) = last_lit {
            plain.push_str(&lit);
        }
        rest = &rest[pos..];
    }
    assert!(plain.contains("(Rao 42)"), "missing (Rao 42): {plain}");
    assert!(
        plain.contains("(Sen, ch. 3)"),
        "missing (Sen, ch. 3): {plain}"
    );
    assert!(plain.contains("(Rao)"), "missing (Rao): {plain}");
}

#[cfg(target_os = "linux")]
#[test]
fn epub_quote_rejects_stale_target_stale_source_and_preserves_draft_on_save_failure() {
    let data = tempfile::tempdir().unwrap();
    let project = book("epub-quote-stale", true);
    fs::write(
        first_scene(&project),
        "---\ntitle: Draft\n---\n\nInitial text.",
    )
    .unwrap();
    let mut desk = Desk::open(project.clone(), 120, 35);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));

    let epub_path = data.path().join("estuary.epub");
    write_test_epub(
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        "",
        &[("ch1.xhtml", "<p>The tide turned.</p>")],
    );

    desk.key(KeyCode::Tab);
    open_test_epub_in_read(
        &mut desk,
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        Some("2019"),
        "The tide turned",
    );
    select_words(&mut desk, 8);

    // 1. Stale target: edit the Write buffer while the preview is open.
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    desk.app.editor.insert('!');
    let before = desk.app.editor.text();
    desk.key(KeyCode::Enter);
    assert!(matches!(desk.app.overlay, Overlay::ProjectSources(_)));
    assert_eq!(desk.app.editor.text(), before);
    desk.key(KeyCode::Esc);

    // 2. Stale source: change sources.json on disk while the preview is open.
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    fs::write(
        project.join("sources.json"),
        r#"[{"id":"other","type":"book","title":"Other"}]"#,
    )
    .unwrap();
    let before = desk.app.editor.text();
    desk.key(KeyCode::Enter);
    assert!(matches!(desk.app.overlay, Overlay::ProjectSources(_)));
    assert_eq!(desk.app.editor.text(), before);
    desk.key(KeyCode::Esc);

    // 3. Source-save failure: park a Drive conflict file beside sources.json so Snapshot::open
    // succeeds and Snapshot::save itself fails; draft stays untouched.
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    fs::write(
        project.join("sources (from Drive, 2026-12-09 12-00).json"),
        "[]",
    )
    .unwrap();
    let before = desk.app.editor.text();
    desk.key(KeyCode::Enter);
    assert!(matches!(desk.app.overlay, Overlay::ProjectSources(_)));
    assert!(
        desk.shows_wrapped("Drive conflict"),
        "expected Snapshot::save Drive conflict error, got:\n{}",
        desk.rows().join("\n")
    );
    assert_eq!(
        desk.app.editor.text(),
        before,
        "draft must stay untouched when source save fails"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn epub_quote_keeps_selection_when_draft_changes_during_source_save() {
    let data = tempfile::tempdir().unwrap();
    let project = book("epub-quote-draft-race", true);
    fs::write(
        first_scene(&project),
        "---\ntitle: Draft\n---\n\nInitial text.",
    )
    .unwrap();
    let mut desk = Desk::open(project.clone(), 120, 35);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));
    let epub_path = data.path().join("estuary.epub");
    write_test_epub(
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        "",
        &[("ch1.xhtml", "<p>The tide turned.</p>")],
    );
    desk.key(KeyCode::Tab);
    open_test_epub_in_read(
        &mut desk,
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        Some("2019"),
        "The tide turned",
    );
    select_words(&mut desk, 8);
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    let before = desk.app.editor.text();
    let external = "---\ntitle: Draft\n---\n\nExternal revision.";
    crate::app::overlays::AFTER_QUOTE_SOURCE_SAVE.with(|hook| {
        hook.set(Some(|path| {
            fs::write(path, "---\ntitle: Draft\n---\n\nExternal revision.").unwrap();
        }))
    });
    desk.key(KeyCode::Enter);
    assert!(matches!(desk.app.overlay, Overlay::ProjectSources(_)));
    assert!(desk.shows_wrapped("The source was saved. Reopen the draft before quoting."));
    assert!(desk.app.epub_has_selection());
    assert_eq!(desk.app.editor.text(), before);
    assert_eq!(fs::read_to_string(first_scene(&project)).unwrap(), external);
    assert!(
        fs::read_to_string(project.join("sources.json"))
            .unwrap()
            .contains("Along the Estuary")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn epub_quote_in_paired_mode_takes_focus_to_write_on_confirm() {
    use crate::app::outline::DeskView;
    use crate::app::pair::{Command, Mode};

    let data = tempfile::tempdir().unwrap();
    let project = book("epub-quote-paired", true);
    fs::write(first_scene(&project), "---\ntitle: Draft\n---\n\n").unwrap();
    let mut desk = Desk::open(project, 120, 35);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));

    let epub_path = data.path().join("estuary.epub");
    write_test_epub(
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        "",
        &[("ch1.xhtml", "<p>The tide turned.</p>")],
    );

    // Put cursor in Write editor, then pair with read.
    desk.key(KeyCode::Tab);
    desk.app.pair.available = true;
    desk.app.pair_command(Command::PairWith(DeskView::Read));
    desk.app.pair_command(Command::Other);
    desk.app.activate_paired_view(DeskView::Read);
    assert_eq!(desk.app.pair.mode, Mode::Pair);
    assert_eq!(desk.app.desk_view, DeskView::Read);

    // Attach and open EPUB on the read side of the pair.
    desk.typed("nAlong the Estuary");
    desk.key(KeyCode::Enter);
    desk.typed("eauthor = Rao, Mira");
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Char('m'));
    desk.typed(epub_path.to_str().unwrap());
    desk.key(KeyCode::Enter);
    for _ in 0..3_000 {
        desk.app.tick_deck();
        desk.app.tick_import();
        desk.draw();
        if desk.shows("Attach to the selected edition") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(desk.shows("Attach to the selected edition"));
    desk.key(KeyCode::Enter);
    desk.key(KeyCode::Enter);
    wait_for_epub_text(&mut desk, "The tide turned");

    select_words(&mut desk, 8);
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    desk.key(KeyCode::Enter);
    assert_eq!(
        desk.app.desk_view,
        DeskView::Write,
        "confirming a quote in paired mode must focus Write"
    );
    assert!(desk.app.editor.text().contains("The tide"));

    desk.app.switch_desk_view(DeskView::Read);
    desk.app.toggle_focus_mode();
    assert_eq!(desk.app.pair.mode, Mode::Focus);
    select_words(&mut desk, 8);
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    desk.key(KeyCode::Enter);
    assert_eq!(desk.app.desk_view, DeskView::Write);
    assert_eq!(desk.app.pair.mode, Mode::Focus);
}

#[cfg(target_os = "linux")]
#[test]
fn epub_quote_rejects_cursor_inside_fenced_and_inline_code() {
    let data = tempfile::tempdir().unwrap();
    let project = book("epub-quote-code", true);
    let fenced = "---\ntitle: Draft\n---\n\n```\nlet x = 1;\n```\n";
    fs::write(first_scene(&project), fenced).unwrap();
    let mut desk = Desk::open(project.clone(), 120, 35);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));

    let epub_path = data.path().join("estuary.epub");
    write_test_epub(
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        "",
        &[("ch1.xhtml", "<p>The tide turned.</p>")],
    );

    // Move cursor onto the `let x = 1;` line inside the fenced code block.
    desk.key(KeyCode::Tab);
    desk.key(KeyCode::Down);
    open_test_epub_in_read(
        &mut desk,
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        Some("2019"),
        "The tide turned",
    );
    select_words(&mut desk, 8);
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    let before = desk.app.editor.text();
    desk.key(KeyCode::Enter);
    assert!(matches!(desk.app.overlay, Overlay::ProjectSources(_)));
    assert!(
        desk.shows_wrapped("Move the cursor out of a code block"),
        "expected code-block rejection, got:\n{}",
        desk.rows().join("\n")
    );
    assert_eq!(desk.app.editor.text(), before);
    assert!(
        !project.join("sources.json").exists(),
        "sources.json must not be created when cursor is inside fenced code"
    );
    desk.key(KeyCode::Esc);

    // Now replace the draft with inline code and place the cursor inside backticks.
    desk.app.editor.set_text("Look at `code here` today.");
    for _ in 0..12 {
        desk.app.editor.right();
    }
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    let before = desk.app.editor.text();
    desk.key(KeyCode::Enter);
    assert!(matches!(desk.app.overlay, Overlay::ProjectSources(_)));
    assert!(
        desk.shows_wrapped("Move the cursor out of a code block"),
        "expected inline-code rejection, got:\n{}",
        desk.rows().join("\n")
    );
    assert_eq!(desk.app.editor.text(), before);
    assert!(
        !project.join("sources.json").exists(),
        "sources.json must not be created when cursor is inside inline code"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn epub_quote_preview_scroll_clamps_and_width_reflow_keeps_selection() {
    let data = tempfile::tempdir().unwrap();
    let project = book("epub-quote-scroll-reflow", true);
    fs::write(first_scene(&project), "---\ntitle: Draft\n---\n\n").unwrap();
    let mut desk = Desk::open(project, 120, 35);
    desk.app
        .commonplace
        .set_paths(data.path().join("Commonplace"), data.path().join("cache"));
    desk.app
        .commonplace
        .set_epub_data_dir(data.path().join("profile"));

    let epub_path = data.path().join("long.epub");
    let mut body = String::new();
    for i in 1..=25 {
        body.push_str(&format!(
            "<p>Paragraph {i:02} carries enough words along the estuary shore to wrap across several lines in the preview box.</p>"
        ));
    }
    write_test_epub(
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        "",
        &[("ch1.xhtml", &body)],
    );

    desk.key(KeyCode::Tab);
    open_test_epub_in_read(
        &mut desk,
        &epub_path,
        "Along the Estuary",
        "Rao, Mira",
        Some("2019"),
        "Paragraph 01",
    );

    // Select several lines in the reader.
    desk.key(KeyCode::Char('v'));
    for _ in 0..16 {
        desk.press(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    }
    assert!(desk.app.epub_has_selection());

    assert_eq!(
        desk.app.epub_layout_measure(),
        Some(76),
        "initial 120-column read view should use the 76-cell measure"
    );

    // Resize to 70 columns so reading_measure(70 - 2) == 68 forces a real width-only reflow.
    desk.term.backend_mut().resize(70, 35);
    desk.draw();
    assert!(
        desk.app.epub_is_loading(),
        "resizing below 78 columns must start a width-only reflow reload"
    );
    wait_for_epub_layout(&mut desk, 68);
    assert!(
        desk.app.epub_has_selection(),
        "width-only reflow must preserve logical EPUB selection"
    );

    // Open Quote into draft, scroll Down well past the bottom, then press Up once:
    // Up must immediately scroll up rather than burning through excess Down presses.
    desk.key(KeyCode::Char('q'));
    assert!(desk.shows("Quote into draft…"));
    for _ in 0..40 {
        desk.key(KeyCode::Down);
    }
    let at_bottom = desk.rows().join("\n");
    desk.key(KeyCode::Up);
    let after_one_up = desk.rows().join("\n");
    assert_ne!(
        at_bottom, after_one_up,
        "pressing Up once from the bottom of the preview must scroll immediately"
    );

    // Trigger another width-only reflow while the preview is already open (70 -> 60 cols,
    // measure 68 -> 58), and press Enter immediately while the reload is still in flight.
    desk.term.backend_mut().resize(60, 35);
    desk.draw();
    assert!(
        desk.app.epub_is_loading(),
        "resizing while preview is open must trigger a width-only reflow"
    );
    desk.key(KeyCode::Enter);
    assert!(
        desk.app.editor.text().contains("Paragraph 01"),
        "confirming a quote during a width-only reflow must still insert cleanly"
    );
}

#[test]
fn file_export_commonplace_offers_both_exports() {
    let mut d = Desk::open(book("export-commonplace-both", true), 80, 24);
    let copies = d.root.join("Copies");
    fs::create_dir_all(&copies).unwrap();
    d.app
        .commonplace
        .set_paths(d.root.join("Commonplace"), d.root.join("commonplace-cache"));
    d.app.commonplace.set_bundle_copies_dir_for_test(copies);
    d.app
        .switch_desk_view(crate::app::outline::DeskView::Outline);

    // Open File › Export Commonplace… and verify both choices are shown.
    d.menu(&["File", "Export Commonplace…"]);
    assert!(
        matches!(d.app.overlay, Overlay::ExportCommonplace { sel: 0 }),
        "expected ExportCommonplace chooser, got {:?}",
        d.app.overlay
    );
    assert!(
        d.shows("Markdown files") && d.shows("WrOS library bundle"),
        "chooser should show both exports:\n{}",
        d.rows().join("\n")
    );

    // Choosing Markdown files opens the Export Markdown destination box.
    d.key(KeyCode::Enter);
    assert!(
        d.shows("Export Markdown to folder:"),
        "choosing Markdown files should open the Export Markdown destination box:\n{}",
        d.rows().join("\n")
    );
    d.key(KeyCode::Esc);

    // Choosing WrOS library bundle opens the Export WrOS library box.
    d.menu(&["File", "Export Commonplace…"]);
    d.key(KeyCode::Down);
    d.key(KeyCode::Enter);
    assert!(
        matches!(d.app.overlay, Overlay::ExportWrosLibrary { .. }),
        "choosing WrOS library bundle should open ExportWrosLibrary, got {:?}",
        d.app.overlay
    );
    assert!(
        d.shows("EXPORT WROS LIBRARY"),
        "expected EXPORT WROS LIBRARY box:\n{}",
        d.rows().join("\n")
    );
}

#[test]
fn export_commonplace_esc_closes_without_exporting() {
    let mut d = Desk::open(book("export-commonplace-esc", true), 80, 24);
    let copies = d.root.join("Copies");
    fs::create_dir_all(&copies).unwrap();
    d.app
        .commonplace
        .set_paths(d.root.join("Commonplace"), d.root.join("commonplace-cache"));
    d.app
        .commonplace
        .set_bundle_copies_dir_for_test(copies.clone());
    d.app
        .switch_desk_view(crate::app::outline::DeskView::Outline);

    d.menu(&["File", "Export Commonplace…"]);
    assert!(matches!(d.app.overlay, Overlay::ExportCommonplace { .. }));

    d.key(KeyCode::Esc);
    assert_eq!(d.app.overlay, Overlay::None);
    assert!(!d.app.commonplace.is_markdown_export_running());
    assert!(!d.app.bundle_export_running());
    assert_eq!(
        fs::read_dir(&copies).unwrap().count(),
        0,
        "Esc in Export Commonplace must not write anything"
    );
}
#[test]
fn cr262_4975348052_help_separates_a_taken_epub_name_from_a_lost_record() {
    for help in [
        include_str!("../assets/help/22-on-disk.md"),
        include_str!("../assets/help/40-read-an-epub.md"),
    ] {
        let flat = help.split_whitespace().collect::<Vec<_>>().join(" ");
        // A free name is automatic only when the filing record is lost too.
        assert!(flat.contains("lost its record of"), "{flat}");
        // A different file at the recorded name needs Find the EPUB again….
        assert!(
            flat.contains("If a different file sits at the recorded name, opening says so"),
            "{flat}"
        );
        assert!(flat.contains("**Find the EPUB again…** then"), "{flat}");
        assert!(!flat.contains("If that name is taken, WrOS picks a free one"));
        assert!(!flat.contains("opening it gives the name back, or a free one"));
    }
}

#[test]
fn cr261_review_key_reference_lists_home_and_end_while_selecting_in_a_pdf() {
    let keys = include_str!("../assets/help/24-every-key.md");
    let flat = keys.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("While you select, Home and End move the caret along its row instead."),
        "{flat}"
    );
    assert!(
        flat.contains("Home then goes back to the start of that same row"),
        "{flat}"
    );
}
fn r148_large_settings(root: &std::path::Path) -> usize {
    let mut store = grimoire_core::productivity::Settings::load(root).unwrap();
    store
        .update(|s| {
            let calendar = grimoire_core::productivity::Schedule::november(2026)?;
            let each = serde_json::to_vec_pretty(&calendar)?.len();
            let count = grimoire_core::statefile::MAX_BYTES / each + 1;
            s.schedule_history
                .extend(std::iter::repeat_n(calendar, count));
            Ok(())
        })
        .unwrap();
    store.value.schedule_history.len()
}
fn r148_tree(root: &std::path::Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(
        root: &std::path::Path,
        at: &std::path::Path,
        out: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>,
    ) {
        for e in fs::read_dir(at).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                walk(root, &e.path(), out);
            } else {
                let p = e.path();
                out.insert(
                    p.strip_prefix(root).unwrap().to_path_buf(),
                    fs::read(&p).unwrap_or_default(),
                );
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(root, root, &mut out);
    out
}
#[test]
fn r148_reload_reads_progress_settings_saved_past_1_mib() {
    let mut d = metric_writer("r148-reload-large", 100, 30);
    metric_clock(&mut d);
    let calendars = r148_large_settings(&d.root);
    let file = d.root.join(".grimoire/writingdeck/productivity.json");
    assert!(fs::metadata(&file).unwrap().len() as usize > grimoire_core::statefile::MAX_BYTES);
    d.app.reload_productivity();
    assert_eq!(d.app.productivity.config.schedule_history.len(), calendars);
    assert_eq!(
        d.app.msg,
        "Recorded metadata explicitly reloaded/retried; prose never replaced"
    );
}
#[test]
fn r148_reload_does_not_report_success_while_history_is_incomplete() {
    let mut d = metric_writer("r148-reload-incomplete", 100, 30);
    metric_clock(&mut d);
    d.typed("first ");
    d.ctrl('s');
    let ledger = d.root.join(".grimoire/writingdeck/ledger");
    assert!(ledger.is_dir());
    // Something the ledger can't account for makes history incomplete.
    fs::write(ledger.join("stray.json"), b"{}").unwrap();
    d.app.reload_productivity();
    assert!(!d.app.productivity.ledger.complete);
    assert_ne!(
        d.app.msg,
        "Recorded metadata explicitly reloaded/retried; prose never replaced"
    );
    assert_eq!(d.app.msg, d.app.productivity.ledger.warning);
}
#[test]
fn r148_check_config_accepts_large_settings_and_leaves_files_unchanged() {
    // check-config also reads the personal diagnostic profile under HOME, so run
    // with a private HOME instead of the developer's own settings.
    if !shelf_home("r148_check_config_accepts_large_settings_and_leaves_files_unchanged") {
        return;
    }
    let mut d = metric_writer("r148-check-config", 100, 30);
    metric_clock(&mut d);
    d.typed("first ");
    d.ctrl('s');
    r148_large_settings(&d.root);
    let day = fs::read_dir(d.root.join(".grimoire/writingdeck/ledger"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    // An interrupted fold that never published its marker: the audit reads the
    // originals in place and must not tidy it up.
    fs::write(day.join("fold.pending"), b"").unwrap();
    let before = r148_tree(&d.root);
    crate::wros_cli::command(
        vec![
            "check-config".to_owned(),
            d.root.to_string_lossy().into_owned(),
        ]
        .into_iter(),
    )
    .expect("check-config accepts what the app saved");
    assert_eq!(r148_tree(&d.root), before);
}
#[test]
fn r264f2_a_fold_that_fails_at_a_checkpoint_marks_history_incomplete() {
    let mut d = metric_writer("r264f2-checkpoint-fold", 100, 30);
    metric_clock(&mut d);
    d.typed("first ");
    d.ctrl('s');
    assert!(d.app.productivity.ledger.complete);
    // A past day with enough parts to fold, and an archive that can't be made.
    let day = d.root.join(".grimoire/writingdeck/ledger/2026-10-01");
    fs::create_dir_all(&day).unwrap();
    for i in 1..=1030u32 {
        fs::write(
            day.join(format!("sx{i}-000001.json")),
            format!(r#"{{"version":1,"session":"sx{i}","part":1,"entries":[]}}"#),
        )
        .unwrap();
    }
    let archive = d.root.join(".grimoire/writingdeck/ledger-archive");
    fs::write(&archive, b"not a folder").unwrap();
    assert!(
        d.app.checkpoint_productivity(true),
        "the save itself succeeded"
    );
    assert!(!d.app.productivity.ledger.complete);
    assert!(
        d.app.productivity.ledger.warning.contains("incomplete"),
        "{}",
        d.app.productivity.ledger.warning
    );
    assert!(!d.app.productivity.snapshot.complete);
    // Once the fold can finish, the next checkpoint reads history again.
    fs::remove_file(&archive).unwrap();
    assert!(d.app.checkpoint_productivity(true));
    assert!(
        d.app.productivity.ledger.complete,
        "{}",
        d.app.productivity.ledger.warning
    );
    assert!(d.app.productivity.snapshot.complete);
}

/// A day's interrupted fold of two empty parts that stopped after archiving the
/// first; `staged` says whether its replacement survived.
fn r264f3_interrupted_fold(root: &std::path::Path, day: &str, staged: bool) -> PathBuf {
    let day_path = root.join(format!(".grimoire/writingdeck/ledger/{day}"));
    let archive = root.join(format!(".grimoire/writingdeck/ledger-archive/{day}"));
    fs::create_dir_all(&day_path).unwrap();
    fs::create_dir_all(&archive).unwrap();
    for s in ["sx1", "sx2"] {
        fs::write(
            day_path.join(format!("{s}-000001.json")),
            format!(r#"{{"version":1,"session":"{s}","part":1,"entries":[]}}"#),
        )
        .unwrap();
    }
    fs::write(
        day_path.join("fold.pending"),
        r#"{"originals":["sx1-000001.json","sx2-000001.json"],"folded":["fx-000001.json"]}"#,
    )
    .unwrap();
    fs::rename(
        day_path.join("sx1-000001.json"),
        archive.join("sx1-000001.json"),
    )
    .unwrap();
    if staged {
        r264f3_stage_replacement(&day_path);
    }
    day_path
}
fn r264f3_stage_replacement(day_path: &std::path::Path) {
    fs::write(
        day_path.join("fx-000001.json.fold"),
        r#"{"version":1,"session":"fx","part":1,"entries":[]}"#,
    )
    .unwrap();
}
#[test]
fn r264f3_a_recovery_that_fails_while_saving_marks_history_incomplete() {
    let mut d = metric_writer("r264f3-flush-recovery", 100, 30);
    metric_clock(&mut d);
    d.typed("first ");
    assert!(d.app.checkpoint_productivity(true));
    assert!(d.app.productivity.snapshot.complete);
    // The Edits overview is open while history is still complete.
    d.app
        .open_productivity(crate::app::productivity::Page::Overview);
    assert!(
        !d.app
            .productivity
            .rows
            .iter()
            .any(|r| r.starts_with("History incomplete")),
        "{:?}",
        d.app.productivity.rows
    );
    // Today's fold stopped after archiving a part, and its replacement is gone.
    let day_path = r264f3_interrupted_fold(&d.root, "2026-10-25", false);
    let page = std::mem::replace(&mut d.app.overlay, Overlay::None);
    d.typed("second ");
    d.app.overlay = page;
    assert!(
        !d.app.checkpoint_productivity(true),
        "the new group is not saved"
    );
    // The open page shows the warning at once, not the old complete rows.
    assert!(
        d.app
            .productivity
            .rows
            .iter()
            .any(|r| r.starts_with("History incomplete")),
        "{:?}",
        d.app.productivity.rows
    );
    assert_eq!(d.app.productivity.ledger.pending_count(), 1);
    assert!(!d.app.productivity.ledger.complete);
    assert!(!d.app.productivity.snapshot.complete);
    assert!(
        d.app.productivity.summary.contains("unavailable"),
        "{}",
        d.app.productivity.summary
    );
    // Retrying while the replacement is still missing stays incomplete.
    assert!(!d.app.checkpoint_productivity(true));
    assert!(!d.app.productivity.snapshot.complete);
    // Once recovery can finish, the next checkpoint saves and rereads history.
    r264f3_stage_replacement(&day_path);
    assert!(d.app.checkpoint_productivity(true));
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    assert!(
        d.app.productivity.ledger.complete,
        "{}",
        d.app.productivity.ledger.warning
    );
    assert!(d.app.productivity.snapshot.complete);
}
#[test]
fn r264f3_a_save_that_finishes_a_fold_rereads_what_the_fold_published() {
    use grimoire_core::accounting::{Ledger, Mode, Role, Source};
    use grimoire_core::measure::{Counts, Mutation, Origin};
    let mut d = metric_writer("r264f3-flush-reread", 100, 30);
    metric_clock(&mut d);
    d.typed("first ");
    assert!(d.app.checkpoint_productivity(true));
    // A second window saves a group today after this one loaded its ledger.
    let mut other = Ledger::load(&d.root);
    let now = d.app.productivity.clock.now();
    other
        .observe(
            &now,
            Source {
                path: "manuscript/other.md".into(),
                role: Role::Manuscript,
            },
            Mode::Drafting,
            Mutation {
                origin: Origin::Typing,
                counts: Counts {
                    added: 7,
                    inserted_chars: 28,
                    operations: 1,
                    ..Counts::default()
                },
            },
            vec![],
        )
        .unwrap();
    other.flush().unwrap();
    // A fold of that window's part stopped after archiving it; its staged
    // replacement carries the group under the fold's own ID.
    let day_path = d.root.join(".grimoire/writingdeck/ledger/2026-10-25");
    let archive = d
        .root
        .join(".grimoire/writingdeck/ledger-archive/2026-10-25");
    fs::create_dir_all(&archive).unwrap();
    let theirs = format!("{}-000001.json", other.session);
    let mut part: serde_json::Value =
        serde_json::from_slice(&fs::read(day_path.join(&theirs)).unwrap()).unwrap();
    part["session"] = "fx".into();
    part["entries"][0]["id"] = "fx-1".into();
    fs::write(
        day_path.join("fx-000001.json.fold"),
        serde_json::to_vec_pretty(&part).unwrap(),
    )
    .unwrap();
    fs::write(
        day_path.join("sx1-000001.json"),
        r#"{"version":1,"session":"sx1","part":1,"entries":[]}"#,
    )
    .unwrap();
    fs::write(
        day_path.join("fold.pending"),
        format!(r#"{{"originals":["sx1-000001.json","{theirs}"],"folded":["fx-000001.json"]}}"#),
    )
    .unwrap();
    fs::rename(day_path.join(&theirs), archive.join(&theirs)).unwrap();
    d.typed("second ");
    assert!(d.app.checkpoint_productivity(true));
    assert!(
        !day_path.join("fold.pending").exists(),
        "the save finished the fold"
    );
    assert!(
        d.app
            .productivity
            .ledger
            .known
            .iter()
            .any(|e| e.id == "fx-1"),
        "the other window's group is counted"
    );
    assert!(d.app.productivity.snapshot.complete);
}
#[test]
fn another_window_saves_its_edits_without_adding_to_recovered_sprint_progress() {
    use grimoire_core::accounting::Ledger;
    use grimoire_core::productivity::{Reading, Settings as SprintSettings, Sprint, SprintKind};
    let mut d = metric_writer("sprint-second-window", 100, 30);
    metric_clock(&mut d);
    let at = d.app.productivity.clock.now();
    assert!(d.app.productivity.sprint.is_none());
    let mut other = SprintSettings::load(&d.root).unwrap();
    other
        .update(|settings| {
            let mut sprint = Sprint::new(
                settings.allocate()?,
                SprintKind::Words,
                3,
                &at,
                Some(0),
                false,
            )?;
            sprint.advance_reading(&at, Reading::Held);
            settings.sprint = Some(sprint);
            Ok(())
        })
        .unwrap();
    d.app.paste("three unrelated words ");
    assert!(d.app.checkpoint_productivity(true));
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    assert!(!Ledger::load(&d.root).known.is_empty());
    let mut back = SprintSettings::load(&d.root).unwrap();
    back.update(|settings| {
        let s = settings.sprint.as_mut().unwrap();
        assert!(s.settle_held(Reading::Complete(3), false));
        assert_eq!(s.progress, 0);
        assert!(!s.metrics_incomplete);
        Ok(())
    })
    .unwrap();
}

#[test]
fn failed_sprint_settlement_still_publishes_paused_edits_without_sprint_credit() {
    check_failed_settlement(false);
}

#[test]
fn reload_accepts_the_same_sprint_settlement_saved_in_another_window() {
    check_failed_settlement(true);
}

fn check_failed_settlement(other_saved: bool) {
    use grimoire_core::accounting::Ledger;
    use grimoire_core::productivity::{Reading, Settings as SprintSettings};
    let mut d = metric_writer(
        if other_saved {
            "matching-settlement"
        } else {
            "sprint-settlement-retry"
        },
        100,
        30,
    );
    metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    let p = &mut d.app.productivity;
    let at = p.clock.now();
    p.update(|settings| {
        let sprint = settings.sprint.as_mut().unwrap();
        sprint.advance_reading(&at, Reading::Held);
        sprint.anchor_ms = None;
        Ok(())
    })
    .unwrap();
    let file = d.root.join(".grimoire/writingdeck/productivity.json");
    let saved = fs::read(&file).unwrap();
    // A valid external change keeps the held interval on disk but prevents saving.
    let mut changed = saved.clone();
    changed.push(b' ');
    fs::write(&file, &changed).unwrap();
    assert!(!d.app.checkpoint_productivity(true));
    assert!(!d.app.productivity.sprint.as_ref().unwrap().held_unsettled);
    assert!(
        SprintSettings::load(&d.root)
            .unwrap()
            .value
            .sprint
            .unwrap()
            .held_unsettled
    );
    d.app.paste("paused words ");
    assert!(!d.app.checkpoint_productivity(true));
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    assert!(!Ledger::load(&d.root).known.is_empty());
    let mut reopened = SprintSettings::load(&d.root).unwrap().value.sprint.unwrap();
    assert!(reopened.settle_held(Reading::Complete(2), false));
    assert_eq!(reopened.progress, 0);
    assert_eq!(fs::read(&file).unwrap(), changed);
    if other_saved {
        let mut other = SprintSettings::load(&d.root).unwrap();
        other
            .update(|settings| {
                assert!(
                    settings
                        .sprint
                        .as_mut()
                        .unwrap()
                        .settle_held(Reading::Complete(19), false)
                );
                settings
                    .sprint
                    .as_mut()
                    .unwrap()
                    .stop_reading(&at, Reading::Complete(19));
                Ok(())
            })
            .unwrap();
        d.app.reload_productivity();
        assert_eq!(d.app.productivity.ledger.pending_count(), 0);
        assert_eq!(
            d.app.productivity.sprint.as_ref().unwrap().segment_start,
            Some(19)
        );
        assert_eq!(
            d.app.productivity.sprint.as_ref().unwrap().status,
            grimoire_core::productivity::SprintStatus::Stopped
        );
        #[cfg(unix)]
        fs::File::open(&d.root).unwrap().try_lock().unwrap();
    } else {
        fs::write(&file, saved).unwrap();
        assert!(d.app.checkpoint_productivity(true));
    }
    assert!(!Ledger::load(&d.root).known.is_empty());
    let sprint = SprintSettings::load(&d.root).unwrap().value.sprint.unwrap();
    assert!(!sprint.held_unsettled && !sprint.metrics_incomplete);
    assert_eq!(sprint.progress, 0);
}

#[cfg(unix)]
#[test]
fn ordinary_productivity_settings_cannot_race_a_sprint_checkpoint() {
    let mut d = metric_writer("sprint-settings-lock", 100, 30);
    let p = &mut d.app.productivity;
    let old = p.config.idle_seconds;
    let owner = fs::File::open(&d.root).unwrap();
    owner.try_lock().unwrap();
    assert!(
        p.update(|settings| {
            settings.idle_seconds = 42;
            Ok(())
        })
        .is_err()
    );
    assert_eq!(p.config.idle_seconds, old);
    drop(owner);
    p.update(|settings| {
        settings.idle_seconds = 42;
        Ok(())
    })
    .unwrap();
    assert_eq!(p.config.idle_seconds, 42);
    fs::File::open(&d.root).unwrap().try_lock().unwrap();
}

#[test]
fn unavailable_sprint_settings_do_not_block_a_paused_writers_ledger() {
    check_unavailable_settings(false, false);
    check_unavailable_settings(false, true);
    #[cfg(unix)]
    check_unavailable_settings(true, false);
}

fn check_unavailable_settings(follower: bool, unsupported: bool) {
    use grimoire_core::productivity::Reading;
    let mut d = metric_writer(
        &format!("invalid-sprint-reload-{follower}-{unsupported}"),
        100,
        30,
    );
    metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    let p = &mut d.app.productivity;
    let at = p.clock.now();
    p.update(|settings| {
        let s = settings.sprint.as_mut().unwrap();
        s.advance_reading(&at, Reading::Held);
        s.anchor_ms = None;
        Ok(())
    })
    .unwrap();
    let path = d.root.join(".grimoire/writingdeck/productivity.json");
    let valid = fs::read(&path).unwrap();
    d.app.productivity = crate::app::productivity::Productivity::load(&d.root);
    #[cfg(unix)]
    if follower {
        let owner = fs::File::open(&d.root).unwrap();
        owner.try_lock().unwrap();
        assert!(d.app.checkpoint_productivity(true));
    }
    fs::write(&path, b"invalid").unwrap();
    d.app.paste("paused ");
    assert!(!d.app.checkpoint_productivity(true));
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    assert!(
        !grimoire_core::accounting::Ledger::load(&d.root)
            .known
            .is_empty()
    );
    if !follower {
        d.app.paste("more paused words ");
        assert!(!d.app.checkpoint_productivity(true));
        assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    }
    let record = fs::read_dir(d.root.join(".grimoire/writingdeck"))
        .unwrap()
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("interrupted-sprint-v1-")
        })
        .map(|e| e.path());
    fs::write(path, valid).unwrap();
    let future = br#"{"version":999}"#;
    if unsupported {
        fs::write(record.as_ref().unwrap(), future).unwrap();
    }
    d.app.productivity = crate::app::productivity::Productivity::load(&d.root);
    assert!(d.app.checkpoint_productivity(true));
    assert_eq!(
        d.app
            .productivity
            .sprint
            .as_ref()
            .unwrap()
            .metrics_incomplete,
        !follower
    );
    assert_eq!(d.app.productivity.sprint.as_ref().unwrap().progress, 0);
    assert!(!d.app.productivity.sprint.as_ref().unwrap().held_unsettled);
    if unsupported {
        assert_eq!(fs::read(record.unwrap()).unwrap(), future);
    }
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
}

#[test]
fn stop_cannot_target_a_successor_adopted_during_the_command() {
    check_sprint_successor(false);
}

#[test]
fn a_break_prompt_cannot_target_a_successor_adopted_before_submission() {
    check_sprint_successor(true);
}

#[test]
fn a_break_to_pause_work_cannot_become_standalone_when_recovery_finishes() {
    check_recovered_completion(false);
}

#[test]
fn stop_preserves_the_completion_and_award_saved_by_recovery() {
    check_recovered_completion(true);
}

fn check_recovered_completion(stop: bool) {
    use grimoire_core::productivity::{Reading, Settings as SprintSettings, SprintStatus};
    let mut d = metric_writer(
        if stop {
            "stop-completed"
        } else {
            "break-completed"
        },
        100,
        30,
    );
    metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    d.app
        .open_productivity(crate::app::productivity::Page::Sprints);
    let at = d.app.productivity.clock.now();
    d.app.overlay = Overlay::None;
    d.app.paste("one two three ");
    d.app.capture_productivity();
    let p = &mut d.app.productivity;
    p.ledger.flush().unwrap();
    let groups = p.ledger.known.clone();
    p.update(|settings| {
        settings.achievements = true;
        let s = settings.sprint.as_mut().unwrap();
        s.record_published(&groups);
        s.advance_reading(&at, Reading::Held);
        s.anchor_ms = None;
        Ok(())
    })
    .unwrap();
    let id = d.app.productivity.sprint.as_ref().unwrap().id;
    d.app.overlay = Overlay::Productivity {
        page: crate::app::productivity::Page::Sprints,
        sel: 0,
        scroll: None,
    };
    if stop {
        d.key(KeyCode::Char('x'));
        assert!(d.app.msg.contains("already finished"), "{}", d.app.msg);
    } else {
        d.key(KeyCode::Char('b'));
        metric_field(&mut d, "1");
        assert!(
            d.app.msg.contains("Reopen the break prompt"),
            "{}",
            d.app.msg
        );
    }
    let saved = SprintSettings::load(&d.root).unwrap().value;
    assert_eq!(
        saved
            .awards
            .iter()
            .filter(|a| a.id == format!("sprint-{id}"))
            .count(),
        1
    );
    let sprint = saved.sprint.unwrap();
    assert_eq!(sprint.id, id);
    assert_eq!(sprint.status, SprintStatus::Completed);
    assert!(sprint.break_timer.is_none());
}

#[test]
fn a_sprint_key_cannot_act_on_a_break_or_resume_first_seen_during_recovery() {
    use grimoire_core::productivity::{Reading, Settings as SprintSettings};
    for (key, resumed) in [
        ('p', false),
        ('k', false),
        ('x', false),
        ('x', true),
        ('b', true),
    ] {
        let mut d = metric_writer(&format!("adopt-timer-{key}-{resumed}"), 100, 30);
        metric_clock(&mut d);
        metric_new_sprint(&mut d, 1, "3");
        d.key(KeyCode::Esc);
        d.app
            .open_productivity(crate::app::productivity::Page::Sprints);
        let at = d.app.productivity.clock.now();
        let mut store = SprintSettings::load(&d.root).unwrap();
        store
            .update(|s| {
                let sprint = s.sprint.as_mut().unwrap();
                sprint.resume(&at, Some(0))?;
                sprint.advance_reading(&at, Reading::Held);
                Ok(())
            })
            .unwrap();
        d.app.productivity = crate::app::productivity::Productivity::load(&d.root);
        if key == 'b' {
            d.key(KeyCode::Char('b'));
        }
        let mut owner = SprintSettings::load(&d.root).unwrap();
        owner
            .update(|s| {
                let id = s.allocate()?;
                let sprint = s.sprint.as_mut().unwrap();
                assert!(sprint.settle_held(Reading::Complete(0), false));
                if resumed {
                    sprint.resume(&at, Some(0))
                } else {
                    sprint.start_break(id, &at, Some(0), 1)
                }
            })
            .unwrap();
        let expected = SprintSettings::load(&d.root).unwrap().value.sprint;
        if key == 'b' {
            assert!(d.app.checkpoint_productivity(true));
            metric_field(&mut d, "1");
        } else {
            d.key(KeyCode::Char(key));
        }
        assert!(
            d.app.msg.contains("changed in another window"),
            "{}",
            d.app.msg
        );
        assert_eq!(d.app.productivity.sprint, expected);
        assert_eq!(
            SprintSettings::load(&d.root).unwrap().value.sprint,
            expected
        );
    }
}

fn check_sprint_successor(prompt: bool) {
    use grimoire_core::productivity::{Reading, Settings as SprintSettings, Sprint, SprintKind};
    let mut d = metric_writer(
        if prompt {
            "break-successor"
        } else {
            "sprint-successor"
        },
        100,
        30,
    );
    metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    d.app
        .open_productivity(crate::app::productivity::Page::Sprints);
    let at = d.app.productivity.clock.now();
    let mut store = SprintSettings::load(&d.root).unwrap();
    store
        .update(|settings| {
            let mut held = Sprint::new(
                settings.allocate()?,
                SprintKind::Words,
                4,
                &at,
                Some(0),
                false,
            )?;
            held.advance_reading(&at, Reading::Held);
            settings.sprint = Some(held);
            Ok(())
        })
        .unwrap();
    d.app.productivity = crate::app::productivity::Productivity::load(&d.root);
    if prompt {
        d.key(KeyCode::Char('b'));
    }
    let successor = store
        .update(|settings| {
            let id = settings.allocate()?;
            settings.sprint = Some(Sprint::new(id, SprintKind::Words, 5, &at, Some(0), false)?);
            Ok(id)
        })
        .unwrap();
    if prompt {
        assert!(d.app.checkpoint_productivity(true));
        metric_field(&mut d, "1");
    } else {
        d.key(KeyCode::Char('x'));
    }
    assert!(
        d.app.msg.contains("changed in another window"),
        "{}",
        d.app.msg
    );
    let sprint = SprintSettings::load(&d.root).unwrap().value.sprint.unwrap();
    assert_eq!(sprint.id, successor);
    assert!(sprint.break_timer.is_none());
    assert_eq!(
        sprint.status,
        grimoire_core::productivity::SprintStatus::Running
    );
}

#[test]
fn refused_sprint_marker_still_records_edits_and_releases_ownership() {
    let mut d = metric_writer("sprint-marker-conflict", 100, 30);
    metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    let path = d.root.join(".grimoire/writingdeck/productivity.json");
    let mut changed = fs::read(&path).unwrap();
    changed.push(b' ');
    fs::write(&path, &changed).unwrap();
    d.app.paste("record me ");
    assert!(!d.app.checkpoint_productivity(true));
    assert_eq!(d.app.productivity.ledger.pending_count(), 0);
    assert!(
        !grimoire_core::accounting::Ledger::load(&d.root)
            .known
            .is_empty()
    );
    assert_eq!(fs::read(path).unwrap(), changed);
    #[cfg(unix)]
    fs::File::open(&d.root).unwrap().try_lock().unwrap();
}

#[test]
fn paused_sprint_cannot_claim_a_partial_ledger_flush_after_restart() {
    check_partial_sprint_flush(true, false, false);
}

#[test]
fn running_sprint_recovers_only_the_published_prefix_after_force_quit() {
    check_partial_sprint_flush(false, false, false);
}

#[test]
fn interrupted_sprint_publication_without_a_final_checkpoint_is_incomplete() {
    check_partial_sprint_flush(false, true, false);
}

#[test]
fn retrying_a_partial_sprint_flush_in_the_same_window_keeps_the_count_exact() {
    check_partial_sprint_flush(false, false, true);
}

fn check_partial_sprint_flush(paused: bool, fail_settings: bool, retry: bool) {
    use grimoire_core::accounting::{Mode, Role, Source};
    use grimoire_core::measure::{Counts, Mutation, Origin};
    use grimoire_core::productivity::{Reading, Settings as SprintSettings};
    let mut d = metric_writer(
        if fail_settings {
            "failed-settings-partial-flush"
        } else if paused {
            "sprint-partial-flush"
        } else if retry {
            "retry-running-partial-flush"
        } else {
            "running-partial-flush"
        },
        100,
        30,
    );
    metric_clock(&mut d);
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    let p = &mut d.app.productivity;
    let at = p.clock.now();
    if paused {
        p.update(|settings| {
            let sprint = settings.sprint.as_mut().unwrap();
            sprint.advance_reading(&at, Reading::Held);
            sprint.anchor_ms = None;
            Ok(())
        })
        .unwrap();
        p.ledger.complete = false;
    }
    for i in 0..129 {
        p.ledger
            .observe(
                &at,
                Source {
                    path: format!("manuscript/scene-{i}.md").into(),
                    role: Role::Manuscript,
                },
                Mode::Drafting,
                Mutation {
                    origin: Origin::Typing,
                    counts: Counts {
                        added: 1,
                        inserted_chars: 4,
                        operations: 1,
                        ..Counts::default()
                    },
                },
                vec![],
            )
            .unwrap();
    }
    let blocked = d.root.join(format!(
        ".grimoire/writingdeck/ledger/2026-10-25/{}-000002.json",
        p.ledger.session
    ));
    fs::create_dir_all(blocked.parent().unwrap()).unwrap();
    fs::write(&blocked, br#"{"version":999}"#).unwrap();
    if fail_settings {
        let file = d.root.join(".grimoire/writingdeck/productivity.json");
        p.after_sprint_flush = Some(Box::new(move || {
            let mut bytes = fs::read(&file).unwrap();
            bytes.push(b' ');
            fs::write(file, bytes).unwrap();
        }));
    }
    assert!(!d.app.checkpoint_productivity(true));
    if fail_settings {
        assert!(
            d.app
                .productivity
                .warning
                .contains("sprint checkpoint not recorded")
        );
    }
    assert_eq!(d.app.productivity.ledger.pending_count(), 1);
    if !paused && !fail_settings {
        // A zero-group retry must put back the exact saved gain.
        assert!(!d.app.checkpoint_productivity(true));
        let mut exact = SprintSettings::load(&d.root).unwrap().value.sprint.unwrap();
        assert!(exact.settle_held(Reading::Complete(128), false));
        assert_eq!(exact.progress, 128);
        assert!(exact.metrics_incomplete);
        assert_ne!(
            exact.status,
            grimoire_core::productivity::SprintStatus::Completed
        );
        if retry {
            fs::remove_file(&blocked).unwrap();
            assert!(
                d.app.checkpoint_productivity(true),
                "{}",
                d.app.productivity.warning
            );
            let saved = SprintSettings::load(&d.root).unwrap().value.sprint.unwrap();
            assert!(!saved.metrics_incomplete);
            assert_eq!(saved.progress, 129);
            assert_eq!(
                saved.status,
                grimoire_core::productivity::SprintStatus::Completed
            );
            return;
        }
        // A refused settings marker still permits a ledger flush if
        // the fallback can durably flag the saved interval.
        let settings = d.root.join(".grimoire/writingdeck/productivity.json");
        let mut changed = fs::read(&settings).unwrap();
        changed.push(b' ');
        let mut other = SprintSettings::load(&d.root).unwrap();
        other
            .update(|s| {
                s.sprint.as_mut().unwrap().anchor_ms = None;
                assert!(
                    s.sprint
                        .as_mut()
                        .unwrap()
                        .settle_held(Reading::Complete(128), false)
                );
                Ok(())
            })
            .unwrap();
        fs::remove_file(&blocked).unwrap();
        assert!(!d.app.checkpoint_productivity(true));
        assert_eq!(d.app.productivity.ledger.pending_count(), 1);
        assert!(!blocked.exists());
        fs::write(&settings, changed).unwrap();
        assert!(!d.app.checkpoint_productivity(true));
        assert_eq!(d.app.productivity.ledger.pending_count(), 0);
        assert_eq!(
            grimoire_core::accounting::Ledger::load(&d.root).known.len(),
            129
        );
        d.app.productivity = crate::app::productivity::Productivity::load(&d.root);
        assert!(d.app.checkpoint_productivity(true));
        let sprint = SprintSettings::load(&d.root).unwrap().value.sprint.unwrap();
        assert!(sprint.metrics_incomplete);
        assert_eq!(sprint.progress, 128);
        return;
    }
    fs::remove_file(blocked).unwrap();
    let ledger = grimoire_core::accounting::Ledger::load(&d.root);
    assert!(ledger.complete && ledger.known.len() == 128);
    let mut sprint = SprintSettings::load(&d.root).unwrap().value.sprint.unwrap();
    if paused {
        assert!(sprint.metrics_incomplete && !sprint.held_unsettled);
    } else {
        assert!(sprint.held_unsettled);
        assert!(sprint.settle_held(Reading::Complete(128), false));
    }
    assert!(!sprint.settle_held(Reading::Complete(128), false));
    assert_eq!(sprint.metrics_incomplete, paused || fail_settings);
    assert_eq!(
        sprint.progress,
        if paused || fail_settings { 0 } else { 128 }
    );
}

#[test]
fn cr264_words_held_back_when_wros_closes_still_count_after_it_reopens() {
    check_sprint_reopen(false);
}

#[test]
fn complete_history_at_startup_settles_a_sprint_before_the_first_edit() {
    check_sprint_reopen(true);
}

#[cfg(unix)]
#[test]
fn a_follower_recovers_the_saved_gain_after_recording_independent_edits() {
    check_sprint_handoff(true, true);
}

fn check_sprint_reopen(ready: bool) {
    check_sprint_handoff(ready, false);
}

fn check_sprint_handoff(ready: bool, take_over: bool) {
    let tag = if take_over {
        "sprint-takeover"
    } else if ready {
        "sprint-ready"
    } else {
        "cr264-sprint-restart"
    };
    let mut d = metric_writer(tag, 100, 30);
    let clock = metric_clock(&mut d);
    d.typed("first ");
    d.ctrl('s');
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    // A past day with enough parts to fold, and an archive that can't be made.
    let day = d.root.join(".grimoire/writingdeck/ledger/2026-10-01");
    fs::create_dir_all(&day).unwrap();
    for i in 1..=1030u32 {
        fs::write(
            day.join(format!("sx{i}-000001.json")),
            format!(r#"{{"version":1,"session":"sx{i}","part":1,"entries":[]}}"#),
        )
        .unwrap();
    }
    let archive = d.root.join(".grimoire/writingdeck/ledger-archive");
    fs::write(&archive, b"not a folder").unwrap();
    d.app.paste("one two ");
    metric_advance(&clock, 1000);
    assert!(d.app.checkpoint_productivity(true));
    assert!(d.app.productivity.sprint.as_ref().unwrap().held_unsettled);
    if ready {
        fs::remove_file(&archive).unwrap();
    }
    let open_window = |root: &std::path::Path| {
        let setup = Setup {
            music: music::Config::default(),
            theme: theme::default_theme(),
            settings: Settings::default(),
            background: false,
        };
        let mut app = App::with(Project::load(root).unwrap(), setup).unwrap();
        isolate_desk_storage(&mut app, root);
        app
    };
    #[cfg(unix)]
    let follower = if ready {
        let path = d.root.join(".grimoire/writingdeck/productivity.json");
        let before = fs::read(&path).unwrap();
        let mut second = open_window(&d.root);
        assert!(second.productivity.sprint.as_ref().unwrap().held_unsettled);
        assert_eq!(fs::read(&path).unwrap(), before);
        second.overlay = Overlay::None;
        second.paste("other window ");
        assert!(second.checkpoint_productivity(true));
        assert_eq!(second.productivity.ledger.pending_count(), 0);
        assert_eq!(fs::read(&path).unwrap(), before);
        second.open_productivity(crate::app::productivity::Page::Sprints);
        std::mem::swap(&mut d.app, &mut second);
        d.key(KeyCode::Char('x'));
        std::mem::swap(&mut d.app, &mut second);
        assert!(second.productivity.sprint.as_ref().unwrap().held_unsettled);
        assert_eq!(fs::read(&path).unwrap(), before);
        Some(second)
    } else {
        None
    };
    // Drop the first window's ownership before simulating a restart.
    d.app.productivity = crate::app::productivity::Productivity::load(&d.root);
    #[cfg(unix)]
    if take_over {
        let mut second = follower.unwrap();
        second.overlay = Overlay::None;
        assert!(second.checkpoint_productivity(true));
        let sprint = second.productivity.sprint.as_ref().unwrap();
        assert_eq!(sprint.progress, 2);
        assert!(!sprint.metrics_incomplete && !sprint.held_unsettled);
        second.reload_productivity();
        assert_eq!(second.productivity.sprint.as_ref().unwrap().progress, 2);
        return;
    }
    let mut stale = ready.then(|| open_window(&d.root));
    if let Some(window) = stale.as_mut() {
        // Simulate loading the settings before another window settled,
        // without first observing a busy lock.
        std::mem::swap(&mut window.productivity, &mut d.app.productivity);
    }
    d.app = open_window(&d.root);
    d.app.overlay = Overlay::None;
    let clock = metric_clock(&mut d);
    if ready {
        assert_eq!(d.app.productivity.sprint.as_ref().unwrap().progress, 2);
        let mut stale = stale.unwrap();
        stale.overlay = Overlay::None;
        stale.paste("queued before handoff ");
        assert!(
            stale.checkpoint_productivity(true),
            "{}",
            stale.productivity.warning
        );
        assert_eq!(stale.productivity.ledger.pending_count(), 0);
        assert_eq!(stale.productivity.sprint.as_ref().unwrap().progress, 2);
        #[cfg(unix)]
        if let Some(mut second) = follower {
            second.overlay = Overlay::None;
            second.paste("another edit ");
            assert!(
                second.checkpoint_productivity(true),
                "{}",
                second.productivity.warning
            );
            assert_eq!(second.productivity.ledger.pending_count(), 0);
            assert_eq!(second.productivity.sprint.as_ref().unwrap().progress, 2);
        }
        d.app.paste("paused ");
        assert!(d.app.checkpoint_productivity(true));
        let s = d.app.productivity.sprint.as_ref().unwrap();
        assert_eq!(s.progress, 2);
        assert!(!s.metrics_incomplete && !s.held_unsettled);
        return;
    }
    metric_advance(&clock, 1000);
    assert!(d.app.checkpoint_productivity(true));
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert!(s.held_unsettled && s.progress == 0, "{s:?}");
    // Resuming now would drop those words, so it waits.
    d.app
        .open_productivity(crate::app::productivity::Page::Sprints);
    d.key(KeyCode::Char('p'));
    assert!(d.app.msg.contains("catching up"), "{}", d.app.msg);
    assert!(
        d.app
            .productivity
            .sprint
            .as_ref()
            .unwrap()
            .effective_paused()
    );
    d.key(KeyCode::Char('b'));
    metric_field(&mut d, "1");
    assert!(
        d.app
            .productivity
            .sprint
            .as_ref()
            .unwrap()
            .break_timer
            .is_none()
    );
    d.app
        .open_productivity(crate::app::productivity::Page::Sprints);
    d.key(KeyCode::Char('x'));
    assert!(d.app.msg.contains("catching up"), "{}", d.app.msg);
    // Once history is back, the two words count, and the sprint resumes.
    fs::remove_file(&archive).unwrap();
    metric_advance(&clock, 1000);
    assert!(d.app.checkpoint_productivity(true));
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert!(!s.held_unsettled && !s.metrics_incomplete, "{s:?}");
    assert_eq!(s.progress, 2, "{s:?}");
    d.key(KeyCode::Char('p'));
    assert!(
        !d.app
            .productivity
            .sprint
            .as_ref()
            .unwrap()
            .effective_paused(),
        "{}",
        d.app.msg
    );
}
#[test]
fn r264f3_a_word_sprint_waits_while_history_is_briefly_incomplete() {
    use grimoire_core::productivity::SprintStatus;
    let mut d = metric_writer("r264f3-sprint-held", 100, 30);
    let clock = metric_clock(&mut d);
    d.typed("first ");
    d.ctrl('s');
    metric_new_sprint(&mut d, 1, "3");
    d.key(KeyCode::Esc);
    // A past day with enough parts to fold, and an archive that can't be made.
    let day = d.root.join(".grimoire/writingdeck/ledger/2026-10-01");
    fs::create_dir_all(&day).unwrap();
    for i in 1..=1030u32 {
        fs::write(
            day.join(format!("sx{i}-000001.json")),
            format!(r#"{{"version":1,"session":"sx{i}","part":1,"entries":[]}}"#),
        )
        .unwrap();
    }
    let archive = d.root.join(".grimoire/writingdeck/ledger-archive");
    fs::write(&archive, b"not a folder").unwrap();
    d.app.paste("one two ");
    metric_advance(&clock, 1000);
    assert!(d.app.checkpoint_productivity(true));
    assert!(!d.app.productivity.ledger.complete);
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert_eq!(s.status, SprintStatus::Running);
    assert!(
        !s.metrics_incomplete,
        "every edit was recorded, so the sprint only waits"
    );
    // Pausing now couldn't count "one two", so it waits too.
    d.app
        .open_productivity(crate::app::productivity::Page::Sprints);
    d.key(KeyCode::Char('p'));
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert!(!s.effective_paused(), "{}", d.app.msg);
    assert!(d.app.msg.contains("catching up"), "{}", d.app.msg);
    // So does starting a break, which pauses the work sprint.
    d.key(KeyCode::Char('b'));
    d.key(KeyCode::Enter);
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert!(
        s.break_timer.is_none() && !s.metrics_incomplete,
        "{}",
        d.app.msg
    );
    assert!(d.app.msg.contains("catching up"), "{}", d.app.msg);
    d.key(KeyCode::Esc);
    d.app.paste("three ");
    metric_advance(&clock, 1000);
    assert!(d.app.checkpoint_productivity(true));
    assert!(!d.app.productivity.ledger.complete);
    // Once the fold can finish, the words written meanwhile count.
    fs::remove_file(&archive).unwrap();
    metric_advance(&clock, 1000);
    assert!(d.app.checkpoint_productivity(true));
    assert!(
        d.app.productivity.ledger.complete,
        "{}",
        d.app.productivity.ledger.warning
    );
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert_eq!(s.status, SprintStatus::Completed, "{s:?}");
}
#[test]
fn cr264_4985956295_a_timed_sprint_pauses_and_stops_while_history_is_incomplete() {
    let mut d = metric_writer("cr264-timed-held", 100, 30);
    let clock = metric_clock(&mut d);
    d.typed("first ");
    d.ctrl('s');
    metric_new_sprint(&mut d, 0, "5");
    d.key(KeyCode::Esc);
    let day = d.root.join(".grimoire/writingdeck/ledger/2026-10-01");
    fs::create_dir_all(&day).unwrap();
    for i in 1..=1030u32 {
        fs::write(
            day.join(format!("sx{i}-000001.json")),
            format!(r#"{{"version":1,"session":"sx{i}","part":1,"entries":[]}}"#),
        )
        .unwrap();
    }
    let archive = d.root.join(".grimoire/writingdeck/ledger-archive");
    fs::write(&archive, b"not a folder").unwrap();
    d.app.paste("one two ");
    metric_advance(&clock, 1000);
    assert!(d.app.checkpoint_productivity(true));
    assert!(!d.app.productivity.ledger.complete);
    d.app
        .open_productivity(crate::app::productivity::Page::Sprints);
    // A break starts right away too, and doesn't count history that's only
    // catching up as lost.
    d.key(KeyCode::Char('b'));
    d.key(KeyCode::Enter);
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert!(s.break_timer.is_some(), "{}", d.app.msg);
    assert!(!s.metrics_incomplete, "{s:?}");
    d.key(KeyCode::Char('p'));
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert!(
        s.effective_paused(),
        "a timer pauses right away: {}",
        d.app.msg
    );
    d.key(KeyCode::Char('x'));
    let s = d.app.productivity.sprint.as_ref().unwrap();
    assert_eq!(
        s.status,
        grimoire_core::productivity::SprintStatus::Stopped,
        "{}",
        d.app.msg
    );
}
#[test]
fn r264f3_progress_help_gives_commands_a_writer_can_run() {
    let help = include_str!("../assets/help/33-productivity.md");
    // The executable is grimoire, and the audit needs a project.
    assert!(!help.contains("`wros "), "a bare wros command can't be run");
    assert!(help.contains("`grimoire wros check-config PROJECT`"));
}
#[test]
fn r264f3_progress_help_warns_about_rc35_totals_during_a_fold() {
    let help = include_str!("../assets/help/33-productivity.md");
    let folding = help
        .split("\n\n")
        .find(|p| p.contains("ledger-archive"))
        .expect("the folding paragraph");
    // The same paragraph says totals stay the same, so it names the exception.
    assert!(folding.contains("stay the same"));
    assert!(
        folding.contains("rc35 can show smaller totals"),
        "{folding}"
    );
}

fn review_desk() -> Desk {
    let root = grimoire_core::paths::home().join("Draft");
    fs::create_dir_all(&root).unwrap();
    project::scaffold(&root).unwrap();
    fs::create_dir_all(root.join(".grimoire")).unwrap();
    fs::write(root.join(".grimoire/progress.toml"), "").unwrap();
    fs::create_dir_all(root.join("research")).unwrap();
    fs::write(root.join("research/side.md"), "Other words.").unwrap();
    let mut d = Desk::open(root, 160, 40);
    d.app.focus = Focus::Editor;
    d
}

#[cfg(target_os = "linux")]
#[test]
fn r5_a_queued_close_closes_the_tab_that_requested_it() {
    if !shelf_home("r5_a_queued_close_closes_the_tab_that_requested_it") {
        return;
    }
    use crate::app::outline::DeskView::{Read, Write};
    use crate::app::pair::Command;
    let mut d = review_desk();
    d.app.pair.available = true;
    d.app.pair.command(Command::OpenBeside(Read), Write);
    d.app.switch_desk_view(Read);
    d.app.pair.command(Command::NextShow, Read);
    d.app.pair.check_screens_before_edit = true;
    d.app.pair_command(Command::Close);
    let edit = d.app.pair.edits_waiting_for_screens.pop().unwrap();
    d.app.switch_desk_view(Write);
    assert!(d.app.pair.holds(Read));
    d.app
        .apply_screen_edit(edit.command, edit.view, &edit.setup);
    assert!(!d.app.pair.holds(Read));
    assert!(d.app.pair.holds(Write));
    assert_eq!(d.app.desk_view, Write);
}

#[test]
fn r5_quit_with_the_project_away_still_saves_an_outline_draft() {
    if !shelf_home("r5_quit_with_the_project_away_still_saves_an_outline_draft") {
        return;
    }
    use crate::app::outline::DeskView::Outline;
    let mut d = review_desk();
    let library = tempfile::tempdir().unwrap();
    d.app.commonplace.set_paths(
        library.path().join("Commonplace"),
        library.path().join("cache"),
    );
    d.app.switch_desk_view(Outline);
    d.key(KeyCode::Char('n'));
    d.typed("The cistern has a second gate.");
    assert!(d.app.has_active_outline_draft());
    let away = d.root.with_extension("away");
    fs::rename(&d.root, &away).unwrap();
    let can_quit = d.app.try_quit();
    fs::rename(&away, &d.root).unwrap();
    assert!(can_quit, "{}", d.app.msg);
    assert!(
        !d.app.has_active_outline_draft(),
        "quit left the draft unsaved"
    );
    d.draw();
    assert!(d.shows("The cistern has a second gate."));
    drop(d);
    let cache = library.path().join("cache");
    let mut store = grimoire_brain::bounded_store::PagedBrain::open_library(
        &library.path().join("Commonplace"),
        &cache,
    )
    .unwrap();
    let (mut all, mut under) = (Vec::new(), vec![None]);
    while let Some(parent) = under.pop() {
        for row in store.children(parent, 0, 200).unwrap() {
            under.push(Some(row.id));
            all.push(row.body);
        }
    }
    assert!(
        all.iter().any(|t| t == "The cistern has a second gate."),
        "{all:?}"
    );
}

#[test]
fn r5_first_copy_notice_accounts_for_low_battery() {
    if !shelf_home("r5_first_copy_notice_accounts_for_low_battery") {
        return;
    }
    let mut d = review_desk();
    d.app.deck.gauges.battery = Some(20);
    d.app.agree_to_copies(true);
    let backup = &d.app.deck.shell.backup;
    assert!(backup.copies.agreed());
    assert!(backup.notice.contains("when it can"), "{}", backup.notice);
}

#[cfg(target_os = "linux")]
#[test]
fn r14_second_does_not_inherit_heading_positions_from_write() {
    if !shelf_home("r14_second_does_not_inherit_heading_positions_from_write") {
        return;
    }
    let root = book("heading-places", true);
    fs::write(first_scene(&root), "# Rain\n").unwrap();
    let mut d = Desk::open(root, 100, 25);
    d.app.headings = grimoire_core::settings::Headings::Big;
    d.app.formatting = true;
    d.app.dress_editors();
    let mut has_heading = |view| {
        d.app.desk_view = view;
        d.term
            .draw(|f| ui::draw_desk_tile(f, &mut d.app, Some(&mut Vec::new()), None, true, false))
            .unwrap();
        (0..25).any(|y| (0..100).any(|x| d.app.big_letters.at(x, y, 0).is_some()))
    };
    assert!(has_heading(app::outline::DeskView::Write));
    assert!(!has_heading(app::outline::DeskView::Second));
}

#[cfg(target_os = "linux")]
#[test]
fn r5_console_heading_keeps_whole_graphemes() {
    if !shelf_home("r5_console_heading_keeps_whole_graphemes") {
        return;
    }
    let root = book("heading-graphemes", true);
    fs::write(first_scene(&root), "# Ve\u{301} 👩‍💻\n").unwrap();
    let mut desk = Desk::open(root, 100, 25);
    desk.app.headings = grimoire_core::settings::Headings::Big;
    desk.app.formatting = true;
    desk.app.linux_console = false;
    desk.app.dress_editors();
    desk.draw();
    let buffer = desk.term.backend().buffer();
    for grapheme in ["e\u{301}", "👩‍💻"] {
        assert!(
            buffer
                .content()
                .iter()
                .any(|cell| cell.symbol() == grapheme),
            "{grapheme:?} is missing:\n{}",
            desk.screen()
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn r5_copies_include_the_open_new_format_project_without_a_book_worker() {
    if !shelf_home("r5_copies_include_the_open_new_format_project_without_a_book_worker") {
        return;
    }
    let mut d = review_desk();
    // The project can already have its book file even if the app couldn't
    // start its book-file worker. There is no recent entry for this root.
    crate::book_file::give(&d.root).unwrap();
    assert!(d.app.book_file.is_none());
    let dir = tempfile::tempdir().unwrap();
    let (script, env) = crate::drive_shelf::tests::drive(&dir.path().join("drive"));
    let backup = &mut d.app.deck.shell.backup;
    backup.sync.script = Some(script);
    backup.sync.env = env;
    d.app.agree_to_copies(true);
    let started = std::time::Instant::now();
    while d.app.deck.shell.backup.copies.is_running() {
        d.app.tick_copies();
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let kept = &d.app.deck.shell.backup.copies.kept.things;
    assert!(
        kept.get(&d.root.canonicalize().unwrap())
            .is_some_and(|copy| copy.made.is_some()),
        "{kept:?}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn desk_fix_details() {
    if !shelf_home("desk_fix_details") {
        return;
    }
    let mut d = review_desk();
    let scene = first_scene(&d.app.project.root);
    d.menu(&["Project", "Scene details…"]);
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    assert!(d.app.msg.contains("details saved"), "{}", d.app.msg);
    let i = d.app.open.unwrap();
    assert!(d.app.commit_saves());
    let saved = d.app.project.nodes[i].front.clone();
    let parent = scene.parent().unwrap();
    let old = fs::metadata(parent).unwrap().permissions();
    let mut locked = old.clone();
    locked.set_readonly(true);
    fs::set_permissions(parent, locked).unwrap();
    d.app.step_details(true);
    fs::set_permissions(parent, old).unwrap();
    assert!(d.app.msg.contains("couldn't undo"), "{}", d.app.msg);
    assert_eq!(d.app.project.nodes[i].front, saved);
    d.app.step_details(true);
    assert_ne!(d.app.project.nodes[i].front, saved, "{}", d.app.msg);
}
#[test]
fn desk_fix_citation_retry() {
    if !shelf_home("desk_fix_citation_retry") {
        return;
    }
    let mut d = review_desk();
    let path = d.app.project.root.join("sources.json");
    let good = r#"[{"id":"ink","type":"book","title":"Rain","author":[{"family":"Quill"}]}]"#;
    fs::write(&path, "!".repeat(good.len())).unwrap();
    let stamp = fs::metadata(&path).unwrap().modified().unwrap();
    d.app.check_sources_again();
    fs::write(&path, good).unwrap();
    fs::File::open(path).unwrap().set_modified(stamp).unwrap();
    d.app.check_sources_again();
    assert_eq!(
        d.app.editor.names.get("ink").map(String::as_str),
        Some("Quill")
    );
}
#[test]
fn desk_fix_help_tab() {
    if !shelf_home("desk_fix_help_tab") {
        return;
    }
    use crate::app::{
        outline::DeskView::{Help, Write},
        pair::Command,
    };
    let mut d = review_desk();
    d.app.pair.available = true;
    d.app
        .run_action(palette::Action::DeskPair(Command::OpenBeside(Help)));
    d.app.switch_desk_view(Write);
    d.app
        .run_action(palette::Action::DeskPair(Command::NextShow));
    assert!(d.app.pair.alone_with_tabs(Write));
    assert!(d.app.on_the_desk(Help));
}
#[test]
fn desk_fix_close_second() {
    if !shelf_home("desk_fix_close_second") {
        return;
    }
    let mut d = review_desk();
    let original = d.app.editor.text();
    d.app.pair.available = true;
    let note = d.app.project.root.join("research/side.md");
    choose_secondary(&mut d, &note);
    assert!(d.app.second_apart());
    // Another key can arrive before Write is drawn.
    on_key(
        &mut d.app,
        KeyEvent::new(KeyCode::F(11), KeyModifiers::NONE),
        &mut d.armed,
    );
    assert!(!d.app.second_apart());
    assert_eq!(d.app.focus, Focus::Editor);
    assert_eq!(d.app.editor.text(), original);
}
#[test]
fn write_uses_the_primary_editor_after_tree_focus_in_second() {
    if !shelf_home("write_uses_the_primary_editor_after_tree_focus_in_second") {
        return;
    }
    use crate::app::outline::DeskView;
    use grimoire_core::documents::Pane;
    let mut d = review_desk();
    d.app.pair.available = true;
    let note = d.app.project.root.join("research/side.md");
    choose_secondary(&mut d, &note);
    d.app.activate_paired_view(DeskView::Second);
    assert!(d.app.second_apart());
    let saved = d.app.view_editor(Pane::Secondary).unwrap().text();
    let primary_before = d.app.view_editor(Pane::Primary).unwrap().text();
    d.app.focus = Focus::Tree;
    d.app.activate_paired_view(DeskView::Write);
    assert_eq!(d.app.focus, Focus::Tree);
    d.app.focus = d.app.editor_focus();
    d.key(KeyCode::Char('x'));
    assert_eq!(d.app.view_editor(Pane::Secondary).unwrap().text(), saved);
    assert_ne!(
        d.app.view_editor(Pane::Primary).unwrap().text(),
        primary_before
    );
}

#[test]
fn desk_fix_unfiled() {
    if !shelf_home("desk_fix_unfiled") {
        return;
    }
    let mut d = review_desk();
    assert!(d.app.library_is_empty());
    let store = d.app.commonplace.open_store().unwrap();
    // With an empty day already there, a note at the front uses graph placements.
    store
        .ensure_today(chrono::NaiveDate::from_ymd_opt(2026, 1, 1).unwrap())
        .unwrap();
    let (_, place) = store
        .create_placed_note(None, None, "Ink", None, Default::default())
        .unwrap();
    store.remove_placement(place).unwrap();
    assert_eq!(store.unfiled(0, 1).unwrap().len(), 1);
    assert!(!d.app.library_is_empty());
}
#[test]
fn desk_fix_update_with_missing_folder() {
    if !shelf_home("desk_fix_update_with_missing_folder") {
        return;
    }
    let mut d = review_desk();
    d.typed("Ink");
    let root = &d.app.project.root;
    fs::rename(root, root.with_extension("away")).unwrap();
    assert!(d.app.words_are_safe());
    assert!(d.app.parting_words().is_some());
    assert!(!d.app.may_update());
}

#[test]
fn r2_app_update_checks_the_ledger() {
    if !shelf_home("r2_app_update_checks_the_ledger") {
        return;
    }

    let mut d = metric_writer("r2-ledger", 100, 30);
    metric_clock(&mut d);
    d.typed("A line. ");
    d.ctrl('s');
    let directory = d.root.join(".grimoire/writingdeck/ledger/2026-10-25");
    let file = fs::read_dir(directory)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::write(file, b"{\"version\":999}").unwrap();
    d.typed("Next.");
    d.ctrl('s');
    assert!(d.app.productivity.ledger.pending_count() > 0);
    assert!(!d.app.may_update());
}

#[test]
fn r2_app_timeout_allows_another_final_copy() {
    if !shelf_home("r2_app_timeout_allows_another_final_copy") {
        return;
    }

    let mut d = review_desk();
    let copies = &mut d.app.deck.shell.backup.copies;
    copies.agree(true).unwrap();
    assert!(copies.last_one_is_due());
    d.app.expire_copy_wait();
    assert!(d.app.deck.shell.backup.copies.last_one_is_due());
}

#[test]
fn r2_app_second_alone_hears_pictures() {
    if !shelf_home("r2_app_second_alone_hears_pictures") {
        return;
    }
    use crate::app::{
        outline::DeskView::{Second, Write},
        pair::Command,
    };
    let mut d = review_desk();
    d.app.pair.available = true;
    let note = d.app.project.root.join("research/side.md");
    choose_secondary(&mut d, &note);
    d.app
        .run_action(palette::Action::DeskPair(Command::TakeToDesk(1)));
    assert_eq!(d.app.desk_view, Second);
    assert_eq!(d.app.pair.desk_with(Write), Some(0));
    d.app.text_pictures.pending_reply();
    d.draw();
    assert!(!d.app.text_pictures.busy());
}

#[test]
fn r2_app_hide_second_alone() {
    if !shelf_home("r2_app_hide_second_alone") {
        return;
    }
    use crate::app::{
        outline::DeskView::{Second, Write},
        pair::Command,
    };
    let mut d = review_desk();
    d.app.pair.available = true;
    let note = d.app.project.root.join("research/side.md");
    choose_secondary(&mut d, &note);
    d.app
        .run_action(palette::Action::DeskPair(Command::TakeToDesk(1)));
    assert_eq!(d.app.desk_view, Second);
    assert_eq!(d.app.pair.desk_with(Write), Some(0));
    d.app.hide_secondary();
    assert_eq!(d.app.desk_view, Write);
    assert!(!d.app.second_apart());
}

#[test]
fn r2_app_terminal_can_switch() {
    if !shelf_home("r2_app_terminal_can_switch") {
        return;
    }
    use crate::app::{
        outline::DeskView::{Second, Write},
        pair::Command,
    };
    let mut d = review_desk();
    d.app.pair.available = true;
    let note = d.app.project.root.join("research/side.md");
    choose_secondary(&mut d, &note);
    d.app
        .run_action(palette::Action::DeskPair(Command::TakeToDesk(1)));
    assert_eq!(d.app.desk_view, Second);
    assert_eq!(d.app.pair.desk_with(Write), Some(0));
    d.app.pair.available = false;
    d.app.switch_desk_view(Write);
    assert_eq!(d.app.desk_view, Write);
}

#[test]
fn r2_app_terminal_ignores_saved_second() {
    if !shelf_home("r2_app_terminal_ignores_saved_second") {
        return;
    }
    use crate::app::{
        outline::DeskView::{Second, Write},
        pair::Command,
    };
    let mut d = review_desk();
    d.app.pair.available = true;
    let note = d.app.project.root.join("research/side.md");
    choose_secondary(&mut d, &note);
    d.app
        .run_action(palette::Action::DeskPair(Command::TakeToDesk(1)));
    assert_eq!(d.app.desk_view, Second);
    assert_eq!(d.app.pair.desk_with(Write), Some(0));
    d.app.switch_desk_view(Write);
    d.app.pair.available = false;
    assert!(!d.app.second_apart());
}

#[test]
fn r3_app_console() {
    if !shelf_home("r3_app_console") {
        return;
    }
    let mut d = review_desk();
    d.app.linux_console = true;
    d.app.headings = grimoire_core::settings::Headings::Big;
    let other = another_book("more-hills");
    assert!(d.app.open_book(&other));
    assert!(d.app.linux_console && !d.app.editor.big);
}

#[cfg(target_os = "linux")]
#[test]
fn r3_app_tree_page() {
    if !shelf_home("r3_app_tree_page") {
        return;
    }
    let mut d = review_desk();
    d.app.focus = Focus::Tree;
    d.press(KeyEvent::new(
        KeyCode::Char('p'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert!(!d.app.page_view.wanted());
    d.app.focus = Focus::Editor;
    d.press(KeyEvent::new(
        KeyCode::Char('p'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert!(d.app.page_view.wanted(), "{}", d.app.msg);
}

#[test]
fn r3_app_failed_switch() {
    if !shelf_home("r3_app_failed_switch") {
        return;
    }
    use crate::app::{
        outline::DeskView::{Read, Second, Write},
        pair::Command,
    };
    let mut d = review_desk();
    d.app.pair.available = true;
    let note = d.root.join("research/side.md");
    choose_secondary(&mut d, &note);
    d.app.pair_command(Command::TakeToDesk(1));
    d.app.pair_command(Command::OpenBeside(Read));
    d.app.pair_command(Command::Desk(0));
    d.app
        .pair_command(Command::OpenBeside(crate::app::outline::DeskView::Help));
    assert_eq!(d.app.desk_view, Write);
    assert_eq!(d.app.pair.desk_with(Second), Some(1));
    d.app.commonplace.close_store_for_test();
    d.app.commonplace.set_paths(note, d.root.join("cache"));
    let before = d.app.pair.saved.clone();
    d.app.hide_secondary();
    assert!(d.app.msg.contains("Could not open"), "{}", d.app.msg);
    assert_eq!(d.app.pair.saved, before);
}

#[test]
fn r3_app_restart_notice() {
    if !shelf_home("r3_app_restart_notice") {
        return;
    }
    let mut d = review_desk();
    d.app.productivity.unrecorded.added = 1;
    d.app.on_update_applied(wros_sys::UpdateApplied {
        transaction_id: "trial".into(),
        packages: vec![],
    });
    assert!(!d.app.deck.app_restart_requested);
    assert_eq!(
        d.app.deck.shell.update_flow.last_result.as_ref(),
        Some(&d.app.deck.note)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn r3_app_old_sway() {
    if !shelf_home("r3_app_old_sway") {
        return;
    }
    if std::env::var_os("WROS_TEST_OLD_SWAY").is_some() {
        assert!(crate::session::wayland());
        return;
    }
    assert!(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "ui_tests::r3_app_old_sway"])
            .env("WROS_TEST_OLD_SWAY", "1")
            .env("WROS_SESSION", "wgpu")
            .env("WROS_SWAY_SESSION", "1")
            .status()
            .unwrap()
            .success()
    );
}
