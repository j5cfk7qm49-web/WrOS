//! One piece of a writer's work, in a process of its own, so that
//! `tests/stop-anywhere/stop.py` can end it at any step or let a step fail.
//!
//! The script calls this three times: `setup` makes a small invented laptop,
//! `work` does one thing on it the way the running app does, and `look` starts
//! WrOS again and writes down everything a writer would find. Nothing here
//! judges: the script does.

use super::*;
use crate::app::overlays::import::{How, ImportSource, ImportStage, Incoming};
use crate::bring_back::{BringBack, Got, Library};
use crate::copies::{Ask, Copier, Others};
use grimoire_brain::bounded_store::PagedBrain;
use grimoire_brain::library::{Edition, bibliography_for_work};
use grimoire_brain::model::{Builtin, Place};
use grimoire_core::project::Kind;
use serde_json::{Value, json};
use std::time::Instant;

/// A call that changes nothing, for the script to see how far the work is.
fn mark(what: &str) {
    let what = std::ffi::CString::new(format!("/stop-anywhere/{what}")).unwrap();
    unsafe { libc::access(what.as_ptr(), libc::F_OK) };
}

/// Wait here until the script watches this process. Everything that starts WrOS
/// is done by then.
fn begin() {
    let gate = PathBuf::from(std::env::var_os("WROS_STOP_GATE").expect("run by stop.py"));
    // Where only a parent may watch a process, let the script do it too.
    #[cfg(target_os = "linux")]
    unsafe {
        libc::prctl(libc::PR_SET_PTRACER, libc::PR_SET_PTRACER_ANY)
    };
    fs::write(gate.join("ready"), std::process::id().to_string()).unwrap();
    let from = Instant::now();
    while !gate.join("go").exists() {
        assert!(from.elapsed() < Duration::from_secs(30), "nobody watches");
        std::thread::sleep(Duration::from_millis(1));
    }
    mark("begin");
}

/// Without what the test harness would do after it.
fn end() -> ! {
    mark("end");
    std::process::exit(0);
}

/// What WrOS says to the writer, as far as it matters here.
fn said(d: &Desk) {
    let msg = d.app.msg.replace('/', "_");
    mark(&format!(
        "said/{}",
        msg.chars().take(180).collect::<String>()
    ));
}

fn base() -> PathBuf {
    PathBuf::from(std::env::var_os("WROS_STOP_DIR").expect("run by stop.py"))
}

fn home() -> PathBuf {
    base().join("home")
}

fn documents() -> PathBuf {
    home().join("Documents")
}

fn put(path: PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Every word in here ends in a number and is there once, so that each can be
/// looked for.
fn small_project(root: &Path) {
    // Another project says other words: `wrenx101`.
    let other = root.file_name().is_some_and(|n| n == "Another");
    let put = |path: PathBuf, text: &str| {
        let mut before = ' ';
        let mut own = String::new();
        for c in text.chars() {
            if other && before.is_alphabetic() && c.is_ascii_digit() {
                own.push('x');
            }
            own.push(c);
            before = c;
        }
        put(path, &own);
    };
    let scene = |title: &str, body: &str| format!("---\ntitle: {title}\n---\n\n{body}\n");
    for (at, title, words) in [
        (
            "01-Harbour/01-Wren.md",
            "Wren",
            ["wren101 lit the lamp102.", "Müde103 über104 dem 雪105."],
        ),
        (
            "01-Harbour/02-Lamp.md",
            "Lamp",
            ["lamp201 went out202.", "*nobody203* saw204 it."],
        ),
        (
            "01-Harbour/03-Tide.md",
            "Tide",
            ["tide301 came in302.", "the boat303 rose304."],
        ),
        (
            "02-Storm/01-Gale.md",
            "Gale",
            ["gale401 all night402.", "a shutter403 broke404."],
        ),
        (
            "02-Storm/02-Rope.md",
            "Rope",
            ["rope501 held502.", "she503 slept504."],
        ),
    ] {
        put(
            root.join("manuscript").join(at),
            &scene(title, &words.join("\n\n")),
        );
    }
    put(
        root.join("project.toml"),
        "title = \"The Lamp\"\nauthor = \"Q. Quillon\"\n",
    );
    put(
        root.join("notes/Map.md"),
        "map601 with [[Lamp]] and [[Gale]] on it602.\n",
    );
    put(
        root.join("characters/01-Quill.md"),
        "quill701 keeps the rope702.\n",
    );
    put(root.join(".grimoire/progress.toml"), "");
}

/// Parts with chapters in them, for the work on whole folders, and things in
/// them that aren't scenes.
fn with_parts(root: &Path) {
    let at = root.join("manuscript");
    for (file, title, words) in [
        ("03-Deep/01-Reef/01-Coral.md", "Coral", "coral611 red612."),
        ("03-Deep/01-Reef/02-Eel.md", "Eel", "eel613 hid614."),
        ("03-Deep/02-Cave/01-Bat.md", "Bat", "bat615 slept616."),
        ("04-Shore/01-Sand/01-Crab.md", "Crab", "crab617 ran618."),
    ] {
        put(
            at.join(file),
            &format!("---\ntitle: {title}\n---\n\n{words}\n"),
        );
    }
    put(at.join("03-Deep/01-Reef/map.txt"), "not a scene");
    put(
        root.join("notes/Ways.md"),
        "ways619 to [[Coral]] and [[Bat]] and [[Crab]].\n",
    );
}

fn start(root: PathBuf) -> Desk {
    let setup = Setup {
        music: music::Config::default(),
        theme: theme::default_theme(),
        settings: Settings {
            spellcheck: false,
            ..Settings::default()
        },
        background: true,
    };
    // As `main` does it.
    let stranded = project::restore_stranded(&root);
    let mut app = App::with(Project::load(&root).unwrap(), setup).unwrap();
    app.state_file = Some(crate::books::state_path());
    if !stranded.is_empty() {
        app.msg = App::stranded_note(&stranded);
    }
    let mut d = Desk {
        app,
        term: Terminal::new(TestBackend::new(140, 45)).unwrap(),
        armed: false,
        left: false,
        // Its folder is not one to clear away.
        root: PathBuf::new(),
    };
    d.draw();
    d
}

/// What the running app does all the time.
fn tick(d: &mut Desk) {
    d.app.autosave_tick();
    d.app.sync_tick();
    d.app.tick_import();
    d.app.tick_deck();
    d.app.tick_project_names();
}

fn until(d: &mut Desk, what: &str, mut done: impl FnMut(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(40);
    while !done(&d.app) {
        assert!(Instant::now() < end, "{what}: {}", d.app.msg);
        tick(d);
        std::thread::sleep(Duration::from_millis(2));
    }
    d.draw();
}

fn close(mut d: Desk) {
    for _ in 0..3 {
        d.ctrl('q');
        if d.left {
            break;
        }
    }
    mark(if d.left { "closed" } else { "wont-close" });
    said(&d);
    d.app.pins.flush();
    if let Some(book) = d.app.book_file.take() {
        book.finish(crate::book_file::WAIT);
    }
}

/// Put the outline's highlight on the row with this title.
fn pick(d: &mut Desk, title: &str) -> bool {
    for n in &mut d.app.project.nodes {
        n.expanded = true;
    }
    d.app.refresh_visible();
    let nodes = &d.app.project.nodes;
    let there = |&i: &usize| nodes[i].title == title;
    let Some(at) = d.app.visible.iter().position(there) else {
        mark(&format!("no-row/{title}"));
        return false;
    };
    d.app.sel = at;
    d.app.focus = Focus::Tree;
    d.draw();
    true
}

fn open(d: &mut Desk, title: &str) -> bool {
    pick(d, title) && {
        d.key(KeyCode::Enter);
        d.app.focus = Focus::Editor;
        d.app
            .open
            .is_some_and(|i| d.app.project.nodes[i].title == title)
    }
}

fn library() -> Library {
    Library {
        path: documents().join("Commonplace"),
        places: vec![("reader", grimoire_core::paths::data_dir().join("reader"))],
    }
}

fn brain(at: &Path) -> PagedBrain {
    PagedBrain::open_library(at, &home().join(".cache/grimoire/commonplace")).unwrap()
}

fn small_commonplace() {
    let mut store = brain(&library().path);
    for text in ["note801 about lamps802", "note803 about ropes804"] {
        store.create_note_with_text(Place::default(), text).unwrap();
    }
    for (title, name) in [("Lamps", "lamps"), ("Ropes", "ropes")] {
        let work = bibliography_for_work(Builtin::Book, title, &[]);
        let key = store
            .create_work(Place::default(), Edition::new(work, 1))
            .unwrap();
        let file = base().join(format!("{name}.pdf"));
        fs::write(&file, format!("pages about {name}805")).unwrap();
        store.attach_media(key, &file).unwrap();
    }
    put(
        library().places[0].1.join("a.json"),
        "{\"page\":7,\"mark\":\"reading806\"}",
    );
}

/// The stand-in for Google Drive. Made once: it isn't part of any work.
fn drive() -> (PathBuf, Vec<(&'static str, PathBuf)>) {
    let dir = base().join("drive");
    if dir.join("wros-sync").is_file() {
        return (dir.join("wros-sync"), vec![("STUB_DIR", dir)]);
    }
    crate::drive_shelf::tests::drive(&dir)
}

fn state() -> PathBuf {
    home().join(".local/state/copies")
}

/// Everything here goes to the stand-in for Drive.
fn copy_all() -> Vec<String> {
    let mut copier = Copier::new(&state());
    copier.agree(true).unwrap();
    let asks = match library() {
        l if l.path.join("store").is_dir() => vec![Ask::Brain(l.path, l.places)],
        _ => Vec::new(),
    };
    let others = Others {
        documents: documents(),
        known: Vec::new(),
    };
    let (script, env) = drive();
    copier.start(script, env, asks, Some(others));
    let from = Instant::now();
    while copier.is_running() {
        assert!(from.elapsed() < Duration::from_secs(40), "the copy hangs");
        copier.tick();
        std::thread::sleep(Duration::from_millis(2));
    }
    let things = copier.kept.things.values();
    things.filter_map(|t| t.why.clone()).collect()
}

/// Bring back whatever kind of copy is there, as the Backups page does.
fn bring(d: &mut Desk, title: &str) {
    d.app.deck.shell.backup.back = BringBack::new(&state());
    let (script, env) = drive();
    d.app.deck.shell.backup.sync.script = Some(script.clone());
    d.app.deck.shell.backup.sync.env = env.clone();
    d.app
        .deck
        .shell
        .backup
        .back
        .look(script.clone(), env.clone());
    until(d, "looking at Drive", |app| {
        !app.deck.shell.backup.back.is_busy()
    });
    let Some(there) = d.app.deck.shell.backup.back.there.clone() else {
        mark(&format!("said/no list: {}", d.app.msg.replace('/', "_")));
        return;
    };
    let found = there.found.iter().find(|f| f.manifest.title == title);
    let copy = found.expect("the copy").manifest.clone();
    let back = &mut d.app.deck.shell.backup.back;
    back.bring(script, env, copy, documents(), library());
    until(d, "bringing it back", |app| {
        !app.deck.shell.backup.back.is_busy()
    });
    said(d);
    // The books that follow in the background.
    let from = Instant::now();
    while d.app.deck.shell.backup.back.still_there().is_some()
        && from.elapsed() < Duration::from_millis(1500)
    {
        tick(d);
        std::thread::sleep(Duration::from_millis(2));
    }
    d.draw();
}

fn lamp() -> PathBuf {
    documents().join("The Lamp")
}

fn setup(work: &str) {
    let state_file = crate::books::state_path();
    let root = match work {
        "home" => home().join("Writing/The Lamp"),
        _ => lamp(),
    };
    small_project(&root);
    if work.starts_with("part-") {
        with_parts(&root);
    }
    if !matches!(work, "convert") {
        crate::book_file::give(&root).unwrap();
    }
    crate::books::remember(&state_file, &root);
    let mut d = start(root.clone());
    match work {
        // A scene with a past, and things in the Trash.
        "forget" | "version" | "convert" | "save" => {
            assert!(open(&mut d, "Wren"));
            d.typed("old901 ");
            d.ctrl('s');
            assert!(pick(&mut d, "Rope"));
            d.key(KeyCode::Char('d'));
            d.key(KeyCode::Char('y'));
            assert!(open(&mut d, "Wren"));
            d.ctrl('a');
            d.typed("new902 beginning903");
            d.ctrl('s');
        }
        "export" => export(&mut d, true),
        "brain-restore" | "brain-recover" | "notes-back" | "drive" => small_commonplace(),
        "import" => put(
            base().join("Draft.md"),
            "# Draft\n\n## One\n\ndraft911 begins912\n\n***\n\nthen913 more914\n\n## Two\n\nand915 ends916\n",
        ),
        "trash-back" => {
            assert!(pick(&mut d, "Storm"));
            d.key(KeyCode::Char('d'));
            d.key(KeyCode::Char('y'));
        }
        "part-back" => {
            for title in ["Cave", "Deep"] {
                assert!(pick(&mut d, title));
                d.key(KeyCode::Char('d'));
                d.key(KeyCode::Char('y'));
            }
            // Another part has the number by then.
            assert!(pick(&mut d, "Shore"));
            d.app.move_selected(true);
        }
        _ => {}
    }
    close(d);
    match work {
        "project-back" => {
            assert_eq!(copy_all(), Vec::<String>::new());
            fs::rename(lamp(), base().join("away")).unwrap();
            fs::remove_dir_all(state()).unwrap();
            small_project(&documents().join("Another"));
            crate::books::remember(&state_file, &documents().join("Another"));
        }
        "notes-back" => {
            assert_eq!(copy_all(), Vec::<String>::new());
            fs::rename(library().path, base().join("away")).unwrap();
            fs::remove_dir_all(state()).unwrap();
            fs::remove_dir_all(&library().places[0].1).unwrap();
        }
        "drive" => {
            assert_eq!(copy_all(), Vec::<String>::new());
            let mut d = start(root);
            assert!(open(&mut d, "Wren"));
            d.typed("later921 ");
            d.ctrl('s');
            close(d);
            let mut store = brain(&library().path);
            store
                .create_note_with_text(Place::default(), "note922 written later")
                .unwrap();
        }
        "import-project" | "import-replace" | "import-merge" => {
            // The same project from another laptop, where somebody went on.
            let from = home().join("Stick/The Lamp");
            fs::create_dir_all(from.parent().unwrap()).unwrap();
            if work == "import-project" {
                fs::rename(lamp(), &from).unwrap();
            } else {
                grimoire_core::book_copy::copy_book(
                    &lamp(),
                    &from,
                    &Default::default(),
                    &mut |_| {},
                )
                .unwrap();
                put(
                    from.join("manuscript/01-Harbour/02-Lamp.md"),
                    "---\ntitle: Lamp\n---\n\nlamp201 came on931 again932.\n",
                );
                put(
                    from.join("manuscript/02-Storm/03-Calm.md"),
                    "---\ntitle: Calm\n---\n\ncalm933 at last934.\n",
                );
            }
            small_project(&documents().join("Another"));
            crate::books::remember(&state_file, &documents().join("Another"));
        }
        "brain-recover" => {
            // A note that was deleted, and a folder with the notes of before.
            let again = documents().join("Notes again");
            let bundle = base().join("bundle");
            crate::wros_cli_bundle::export_bundle_from(&library().path, &bundle).unwrap();
            crate::wros_cli_bundle::restore_bundle_with_live(
                &bundle,
                &again,
                &library().path,
                false,
            )
            .unwrap();
            let mut store = brain(&library().path);
            let rows = store.children(None, 0, 9).unwrap();
            let note = rows.iter().find(|r| r.body.contains("note801")).unwrap();
            store.delete_note(note.id).unwrap();
            fs::write(base().join("note"), note.id.external_id()).unwrap();
        }
        "brain-restore" => {
            crate::wros_cli_bundle::export_bundle_from(&library().path, &base().join("bundle"))
                .unwrap();
        }
        _ => {}
    }
}

fn export(d: &mut Desk, first: bool) {
    use grimoire_core::export::{ExportOptions, export};
    let options = ExportOptions {
        markdown: true,
        ..ExportOptions::default()
    };
    if !first {
        assert!(open(d, "Wren"));
        d.typed("later921 ");
        d.ctrl('s');
        said(d);
    }
    match export(&d.app.project, &options) {
        Ok(done) => mark(&format!(
            "said/exported {} kept {}",
            done.files.len(),
            done.kept.len()
        )),
        Err(e) => mark(&format!(
            "said/export failed {}",
            format!("{e:#}").replace('/', "_")
        )),
    }
}

fn work(work: &str) {
    if work == "drive" {
        begin();
        let why = copy_all();
        mark(&format!("said/copied {}", why.join("; ").replace('/', "_")));
        end();
    }
    if work == "brain-restore" {
        begin();
        let to = documents().join("Notes again");
        let done = crate::wros_cli_bundle::restore_bundle_with_live(
            &base().join("bundle"),
            &to,
            &library().path,
            false,
        );
        match done {
            Ok(_) => mark("said/restored"),
            Err(e) => mark(&format!("said/{}", format!("{e:#}").replace('/', "_"))),
        }
        end();
    }
    if work == "brain-recover" {
        begin();
        let note = fs::read_to_string(base().join("note")).unwrap();
        let from = documents().join("Notes again").display().to_string();
        let args = ["outline".into(), "recover".into(), from, note];
        match crate::wros_cli::command(args.into_iter()) {
            Ok(()) => mark("said/recovered"),
            Err(e) => mark(&format!("said/{}", format!("{e:#}").replace('/', "_"))),
        }
        end();
    }
    let (root, _) = crate::resolve_project(None).unwrap();
    crate::remember(&root);
    let mut d = start(root);
    if matches!(d.app.overlay, Overlay::Recover { .. }) {
        d.key(KeyCode::Enter);
    }
    // The book file's thread is done with what it does at every start.
    if let Some(book) = &mut d.app.book_file {
        book.take_in_now(Duration::from_secs(20)).wait();
    }
    begin();
    match work {
        "save" => {
            assert!(open(&mut d, "Lamp"));
            d.typed("first921 ");
            d.ctrl('s');
            said(&d);
            d.typed("second922 ");
            assert!(open(&mut d, "Tide"));
            d.typed("third923 ");
            d.ctrl('s');
            said(&d);
            assert!(pick(&mut d, "Gale"));
            d.key(KeyCode::Char('n'));
            d.typed("Fresh");
            d.key(KeyCode::Enter);
            if d.app
                .open
                .is_some_and(|i| d.app.project.nodes[i].title == "Fresh")
            {
                d.typed("fourth924 ");
                d.ctrl('s');
            }
            said(&d);
        }
        "convert" => {
            d.app.open_new_format();
            d.key(KeyCode::Enter);
            until(&mut d, "the move", |app| app.moving.is_none());
            said(&d);
        }
        "home" => {
            d.app.books_home = documents();
            d.app.move_book_home();
            said(&d);
        }
        "move" => {
            for (title, up) in [
                ("Tide", true),
                ("Tide", false),
                ("Tide", false),
                ("Storm", true),
            ] {
                if pick(&mut d, title) {
                    d.app.move_selected(up);
                    said(&d);
                    d.draw();
                }
            }
        }
        "rename" => {
            for (title, to) in [
                ("Lamp", "Lantern"),
                ("Harbour", "Quay"),
                ("Gale", "The Gale"),
            ] {
                if pick(&mut d, title) {
                    d.key(KeyCode::Char('r'));
                    d.typed(to);
                    d.key(KeyCode::Enter);
                    said(&d);
                }
            }
        }
        "trash" => {
            for title in ["Tide", "Storm"] {
                if pick(&mut d, title) && !d.app.selection_in_trash() {
                    d.key(KeyCode::Char('d'));
                    d.key(KeyCode::Char('y'));
                    said(&d);
                }
            }
        }
        // The same with parts, and with a chapter that goes to another part.
        "part-move" => {
            for (title, up) in [("Cave", false), ("Shore", true), ("Deep", true)] {
                if pick(&mut d, title) {
                    d.app.move_selected(up);
                    said(&d);
                    d.draw();
                }
            }
        }
        "part-rename" => {
            for (title, to) in [("Deep", "Depth"), ("Reef", "Reefs"), ("Shore", "Coast")] {
                if pick(&mut d, title) {
                    d.key(KeyCode::Char('r'));
                    d.typed(to);
                    d.key(KeyCode::Enter);
                    said(&d);
                }
            }
        }
        "part-trash" => {
            for title in ["Cave", "Deep"] {
                if pick(&mut d, title) && !d.app.selection_in_trash() {
                    d.key(KeyCode::Char('d'));
                    d.key(KeyCode::Char('y'));
                    said(&d);
                }
            }
        }
        "part-back" => {
            for title in ["Deep", "Cave"] {
                if pick(&mut d, title) && d.app.selection_in_trash() {
                    d.app.restore_selected();
                    said(&d);
                }
            }
        }
        "trash-back" => {
            if pick(&mut d, "Storm") && d.app.selection_in_trash() {
                d.app.restore_selected();
                said(&d);
            }
        }
        "forget" => {
            d.app.open_forget();
            d.key(KeyCode::Tab);
            d.typed("The Lamp");
            d.key(KeyCode::Enter);
            until(&mut d, "forgetting", |app| app.forgetting.is_none());
            said(&d);
        }
        "version" => {
            assert!(open(&mut d, "Wren"));
            d.app.open_history();
            d.draw();
            // The oldest one: how it was before the first change.
            let last = match &d.app.overlay {
                Overlay::History { versions, .. } => versions.len().saturating_sub(1),
                _ => 0,
            };
            for _ in 0..last {
                d.key(KeyCode::Down);
            }
            d.key(KeyCode::Enter);
            d.ctrl('s');
            said(&d);
        }
        "project-back" => bring(&mut d, "The Lamp"),
        "notes-back" => bring(&mut d, "Commonplace"),
        "import-project" | "import-replace" | "import-merge" => {
            let path = home().join("Stick/The Lamp");
            let incoming = Incoming {
                source: ImportSource::Laptop,
                name: "The Lamp".into(),
                project_id: None,
                path,
            };
            let how = match work {
                "import-replace" if lamp().is_dir() => How::Replace(lamp()),
                "import-merge" => How::Merge(lamp()),
                _ => How::New,
            };
            d.app.start_import(incoming, how);
            until(
                &mut d,
                "the import",
                |app| !matches!(&app.overlay, Overlay::Import(state) if matches!(state.stage, ImportStage::Copying { .. })),
            );
            said(&d);
            d.key(KeyCode::Esc);
        }
        "import" => {
            d.app.import_draft(&base().join("Draft.md"));
            said(&d);
        }
        "export" => export(&mut d, false),
        other => panic!("no work called {other}"),
    }
    close(d);
    end();
}

fn shown(p: &Project) -> Vec<Value> {
    let scenes = p
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == Kind::Scene);
    let parents = p.parents();
    scenes
        .map(|(i, n)| {
            let folder = parents[i].map(|up| p.nodes[up].title.clone());
            json!({
                "area": n.area.title(), "folder": folder, "title": n.title, "trash": p.in_trash(i),
                "file": n.path.strip_prefix(&p.root).unwrap(), "text": n.body,
                "conflict": grimoire_core::sync::is_conflict_copy(&n.path),
                "unreadable": n.disk.unavailable.as_ref().map(|u| u.why.clone()),
            })
        })
        .collect()
}

fn notes(at: &Path) -> Value {
    let cache = tempfile::tempdir().unwrap();
    let mut store = match PagedBrain::open_library(at, cache.path()) {
        Ok(store) => store,
        Err(e) => return json!({ "error": e.to_string() }),
    };
    let (mut all, mut under) = (Vec::new(), vec![None]);
    while let Some(parent) = under.pop() {
        match store.children(parent, 0, 200) {
            Ok(rows) => {
                under.extend(rows.iter().map(|r| Some(r.id)));
                all.extend(rows.into_iter().map(|r| r.body));
            }
            Err(e) => return json!({ "error": e.to_string() }),
        }
    }
    json!({ "notes": all })
}

/// Start WrOS again, and write down what is there.
fn look(what: &str) {
    let mut out = serde_json::Map::new();
    let (root, message) = crate::resolve_project(None).unwrap();
    let mut d = start(root.clone());
    let msg = d.app.msg.clone();
    let offered: Vec<Value> = match &d.app.overlay {
        Overlay::Recover { items, .. } => items
            .iter()
            .map(|it| json!({"scene": it.scene.file_name().unwrap().to_string_lossy(), "text": it.text}))
            .collect(),
        _ => Vec::new(),
    };
    if std::env::var_os("WROS_STOP_TAKE").is_some() && !offered.is_empty() {
        d.key(KeyCode::Enter);
    }
    if let Some(book) = &mut d.app.book_file {
        book.take_in_now(Duration::from_secs(20)).wait();
    }
    for _ in 0..5 {
        tick(&mut d);
    }
    out.insert(
        "open".into(),
        json!({
            "root": root.strip_prefix(base()).unwrap_or(&root), "message": message, "msg": msg,
            "notices": d.app.deck.shell.notices.latest().map(|s| s.to_string()),
            "offered": offered, "scenes": shown(&d.app.project),
            "has_book": d.app.book_file.is_some(),
        }),
    );
    close(d);
    let mut projects = serde_json::Map::new();
    for dir in [documents(), home().join("Writing")] {
        for at in fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
        {
            let name = at
                .strip_prefix(home())
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if at.join("store").is_dir() {
                projects.insert(name, notes(&at));
            } else if crate::books::is_book(&at) {
                let p = Project::load(&at).unwrap();
                let words = match grimoire_book::store::is_there(&at) {
                    true => match grimoire_book::store::Store::open(&at) {
                        Ok(store) => {
                            json!({"words": store.book.working().words().join("\n"), "notice": store.notice})
                        }
                        Err(e) => json!({ "error": format!("{e:#}") }),
                    },
                    false => Value::Null,
                };
                projects.insert(name, json!({"scenes": shown(&p), "book": words}));
            } else {
                projects.insert(name, json!("something else"));
            }
        }
    }
    if what == "notes-back" {
        // The books still come, and with them the places in them.
        let mut back = BringBack::new(&state());
        let (script, env) = drive();
        let (mut from, mut left) = (Instant::now(), back.still_there());
        while left.is_some() && from.elapsed() < Duration::from_millis(600) {
            back.tick_media(script.clone(), env.clone());
            let _ = back.tick();
            if back.still_there() != left {
                (from, left) = (Instant::now(), back.still_there());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        for (name, dir) in [
            ("books", library().path.join("files")),
            ("reader", library().places[0].1.clone()),
        ] {
            let files = fs::read_dir(dir).into_iter().flatten().flatten();
            let files = files.filter(|f| !f.file_name().to_string_lossy().starts_with('.'));
            let all: Vec<String> = files
                .map(|f| fs::read_to_string(f.path()).unwrap())
                .collect();
            projects.insert(name.into(), json!({ "notes": all }));
        }
    }
    out.insert("folders".into(), projects.into());
    if what == "drive" {
        // What is on Drive has to come back whole.
        out.insert("drive".into(), from_drive());
    }
    println!("LOOK {}", Value::from(out));
}

fn from_drive() -> Value {
    let (script, env) = drive();
    let new = tempfile::tempdir_in(base()).unwrap();
    let mut back = BringBack::new(&new.path().join("state"));
    let wait = |back: &mut BringBack| loop {
        match back.tick() {
            None if back.is_busy() => std::thread::sleep(Duration::from_millis(2)),
            got => break got,
        }
    };
    back.look(script.clone(), env.clone());
    let there = match wait(&mut back) {
        Some(Ok(Got::There(there))) => there,
        other => return json!({ "error": format!("{other:?}") }),
    };
    let mut out = Vec::new();
    for found in there.found {
        let copy = found.manifest;
        let to = new.path().join(format!("{}-{}", copy.title, copy.number));
        fs::create_dir_all(&to).unwrap();
        let about =
            json!({"title": copy.title, "number": copy.number, "waiting": copy.waiting.len()});
        let library = Library {
            path: to.join("Commonplace"),
            places: Vec::new(),
        };
        back.bring(script.clone(), env.clone(), copy, to.clone(), library);
        let what = match wait(&mut back) {
            Some(Ok(Got::Project { at, lacks })) => {
                json!({"scenes": shown(&Project::load(&at).unwrap()), "lacks": lacks})
            }
            Some(Ok(Got::Notes(got))) => {
                let put = back.settle(&got, &to.join("Commonplace"), false).unwrap();
                json!({"notes": notes(&put.at), "lacks": got.lacks})
            }
            other => json!({ "error": format!("{other:?}") }),
        };
        out.push(json!({"copy": about, "what": what}));
    }
    json!({"found": out, "refused": format!("{:?}", there.refused)})
}

#[test]
#[ignore = "run by tests/stop-anywhere/stop.py"]
fn part() {
    let what = std::env::var("WROS_STOP_WORK").expect("run by stop.py");
    fs::create_dir_all(home()).unwrap();
    std::env::set_current_dir(home()).unwrap();
    grimoire_core::paths::set_data_dir(home().join("data"));
    match std::env::var("WROS_STOP_PART").unwrap().as_str() {
        "setup" => setup(&what),
        "work" => work(&what),
        "look" => look(&what),
        other => panic!("no part called {other}"),
    }
}

/// A small laptop of its own, for the stops that go wrong today. `stop.py`
/// tries every stop. The tests here play the few that matter.
struct Laptop {
    dir: tempfile::TempDir,
    work: &'static str,
    /// What the disk can't do, as `watch.c` knows it.
    disk_like: &'static str,
}

impl Laptop {
    fn new(work: &'static str) -> Option<Self> {
        let dir = tempfile::tempdir().unwrap();
        let new = Self {
            dir,
            work,
            disk_like: "",
        };
        let code = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stop-anywhere/watch.c");
        match std::process::Command::new("cc")
            .arg("-o")
            .arg(new.at("watch"))
            .arg(code)
            .status()
        {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                eprintln!("Skipping the interrupted-write test because there is no C compiler.");
                return None;
            }
            done => assert!(done.expect("starting the C compiler").success()),
        }
        fs::create_dir_all(new.at("laptop/tmp")).unwrap();
        assert!(
            new.start("setup")
                .wait_with_output()
                .unwrap()
                .status
                .success()
        );
        Some(new)
    }

    fn at(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn start(&self, part: &str) -> std::process::Child {
        let home = self.at("laptop/home");
        let mut run = std::process::Command::new(std::env::current_exe().unwrap());
        run.args([
            "--exact",
            "ui_tests::stop_anywhere::part",
            "--ignored",
            "--nocapture",
        ]);
        run.env_clear()
            .envs(
                ["PATH", "LD_LIBRARY_PATH"]
                    .iter()
                    .filter_map(|k| Some((k, std::env::var_os(k)?))),
            )
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("TMPDIR", self.at("laptop/tmp"))
            .env("GRIMOIRE_SHELF_TEST", "1")
            .env("GRIMOIRE_TIMELINE_TEST_DIR", &home)
            .env("WROS_STOP_DIR", self.at("laptop"))
            .env("WROS_STOP_GATE", self.at("gate"))
            .env("WROS_STOP_WORK", self.work)
            .env("WROS_STOP_PART", part)
            .current_dir("/")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        run.spawn().unwrap()
    }

    /// Do the work, and end it right before the nth call like this one, say
    /// `("rename /state.toml", 1)`. Whether it came to that call.
    fn work(&self, stop: Option<(&str, u32)>) -> bool {
        let watch = self.at("watch");
        let _ = fs::remove_dir_all(self.at("gate"));
        fs::create_dir(self.at("gate")).unwrap();
        let mut work = self.start("work");
        while !self.at("gate/ready").exists() {
            assert!(
                work.try_wait().unwrap().is_none(),
                "The test exited before reaching its start gate."
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let mut seen = std::process::Command::new(watch);
        seen.arg(work.id().to_string())
            .arg(self.at("log"))
            .arg(self.at("laptop"));
        seen.env("DISK_LIKE", self.disk_like);
        if let Some((call, n)) = stop {
            seen.args(["kill", &n.to_string()]).env("ONLY_CALLS", call);
        }
        let mut seen = seen.stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut ready = [0; 6];
        std::io::Read::read_exact(seen.stdout.as_mut().unwrap(), &mut ready).unwrap();
        fs::write(self.at("gate/go"), "").unwrap();
        let done = work.wait_with_output().unwrap();
        assert!(seen.wait().unwrap().success(), "the watcher failed");
        // A test that fails by itself is no power cut.
        let cut = std::os::unix::process::ExitStatusExt::signal(&done.status) == Some(9);
        assert!(
            done.status.success() || cut && stop.is_some(),
            "{:?}\n{}\n{}",
            done.status,
            String::from_utf8_lossy(&done.stdout),
            String::from_utf8_lossy(&done.stderr)
        );
        cut
    }

    /// Start WrOS again. What a writer finds.
    fn look(&self) -> Value {
        let out = self.start("look").wait_with_output().unwrap();
        let out = String::from_utf8_lossy(&out.stdout).into_owned();
        let line = out
            .lines()
            .find_map(|l| l.split_once("LOOK {"))
            .unwrap_or_else(|| panic!("{out}"));
        serde_json::from_str(&format!("{{{}", line.1)).unwrap()
    }
}

/// So that the tests below fail for the fault they are about, and for nothing
/// else.
#[test]
fn a_save_that_stops_halfway_keeps_the_scene_and_the_word_that_was_saved() {
    let Some(l) = Laptop::new("save") else { return };
    // The second save of *Lamp*, right before its new words get its name.
    assert!(l.work(Some(("rename 01-Harbour/02-Lamp.md", 2))));
    let scenes = l.look()["folders"]["Documents/The Lamp"]["scenes"].clone();
    let text = |s: &Value| s["text"].as_str().unwrap().to_owned();
    let lamp = scenes
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["title"] == "Lamp");
    let lamp = text(lamp.expect("the scene"));
    assert!(
        lamp.contains("first921") && lamp.contains("lamp201"),
        "{lamp}"
    );
}

/// *Move this project to your projects folder*, and the power goes when the
/// folder has moved, but WrOS hasn't noted yet where to.
#[test]
fn a_project_that_moved_right_before_the_power_went_opens_again() {
    let Some(l) = Laptop::new("home") else { return };
    assert_eq!(l.look()["open"]["root"], "home/Writing/The Lamp");
    assert!(l.work(Some(("rename /state.toml", 1))));
    let look = l.look();
    assert!(look["folders"]["Documents/The Lamp"]["scenes"].is_array());
    assert_eq!(look["open"]["root"], "home/Documents/The Lamp");
}

/// *Merge* a project from a USB stick. The power goes when everything is
/// there, but before WrOS says so, and the writer merges once more.
#[test]
fn a_merge_that_is_done_again_adds_the_same_scene_once() {
    let Some(l) = Laptop::new("import-merge") else {
        return;
    };
    assert!(l.work(Some(("unlink .wros-import-", 1))));
    assert!(!l.work(None));
    let look = l.look();
    let scenes = look["folders"]["Documents/The Lamp"]["scenes"]
        .as_array()
        .unwrap();
    // One that was here already, and one that's new.
    for word in ["on931", "calm933"] {
        let theirs = scenes
            .iter()
            .filter(|s| s["text"].as_str().unwrap().contains(word));
        let files: Vec<_> = theirs.map(|s| s["file"].as_str().unwrap()).collect();
        assert_eq!(files.len(), 1, "{word}: {files:#?}");
    }
}

/// *Replace* a project with the one from a USB stick, and the power goes
/// between the two moves: the old one is aside, the new one isn't there yet.
#[test]
fn a_replaced_project_is_there_whenever_the_power_goes() {
    let Some(l) = Laptop::new("import-replace") else {
        return;
    };
    assert!(l.work(Some(("rename .wros-import-", 2))));
    let look = l.look();
    let scenes = look["folders"]["Documents/The Lamp"]["scenes"].as_array();
    let scenes = scenes.unwrap_or_else(|| panic!("no project there: {look:#}"));
    let says = |words: &str| {
        let mut texts = scenes.iter().filter_map(|s| s["text"].as_str());
        texts.any(|t| t.contains(words))
    };
    assert!(
        says("lamp201 went out202.") && says("tide301 came in302."),
        "{scenes:#?}"
    );
}

/// A save on a USB stick with exFAT, which can't swap two files, and the stick
/// is pulled out in the middle of it.
#[test]
fn a_save_that_stops_on_a_usb_stick_leaves_the_scene_in_its_chapter() {
    let Some(mut l) = Laptop::new("save") else {
        return;
    };
    l.disk_like = "exfat";
    // The old words are aside, the new ones don't have their name yet.
    assert!(l.work(Some(("renameat2 01-Harbour/.~lock.02-Lamp.md", 2))));
    let scenes = l.look()["folders"]["Documents/The Lamp"]["scenes"].clone();
    let scenes = scenes.as_array().unwrap().iter();
    let lamps: Vec<_> = scenes.filter(|s| s["title"] == "Lamp").collect();
    let whole = lamps.iter().any(|s| {
        let text = s["text"].as_str().unwrap_or_default();
        let all = ["lamp201 went out202.", "*nobody203* saw204 it."];
        s["trash"] == false && all.iter().all(|words| text.contains(words))
    });
    assert!(whole, "{lamps:#?}");
}

/// An export over an older one, on the same kind of stick.
#[test]
fn an_older_export_is_there_until_the_new_one_is() {
    let Some(mut l) = Laptop::new("export") else {
        return;
    };
    l.disk_like = "exfat";
    let old = l.at("laptop/home/Documents/The Lamp/exports/the-lamp.epub");
    let before = fs::read(&old).unwrap();
    assert!(l.work(Some(("renameat2 exports/.~lock.the-lamp.epub", 2))));
    assert!(!old.exists(), "it stopped too early or too late");
    l.look();
    let now = fs::read(&old).expect("neither the old one nor the new one");
    assert!(now == before, "{} bytes of {}", now.len(), before.len());
}

/// Moving a scene on a drive that has no careful rename and no second names
/// for a file, as some network drives and cloud folders do. There WrOS copies
/// the scene. If the copy is cut short, the start after it takes the empty one
/// for the scene.
#[test]
fn an_unidentified_empty_claim_never_hides_the_previous_scene() {
    let Some(mut l) = Laptop::new("save") else {
        return;
    };
    l.disk_like = "plain";
    assert!(l.work(Some(("write 01-Harbour/.wros-pouring-", 1))));
    let look = l.look();
    let scenes = look["folders"]["Documents/The Lamp"]["scenes"]
        .as_array()
        .unwrap();
    assert!(
        scenes
            .iter()
            .any(|s| s["trash"] == false
                && s["text"].as_str().unwrap().contains("lamp201 went out202.")),
        "{scenes:?}"
    );
}

#[test]
fn a_move_stopped_before_linking_keeps_rope_in_storm() {
    for call in [
        "linkat .~lock.02-Rope.md",
        "linkat .~lock..grimoire-moving-2",
    ] {
        let Some(mut l) = Laptop::new("move") else {
            return;
        };
        l.disk_like = "nfs";
        assert!(l.work(Some((call, 1))), "{call}");
        let look = l.look();
        let scenes = look["folders"]["Documents/The Lamp"]["scenes"]
            .as_array()
            .unwrap();
        assert!(
            scenes.iter().any(|s| s["folder"] == "Storm"
                && s["title"] == "Rope"
                && s["trash"] == false
                && s["text"].as_str().unwrap().contains("rope501 held502")),
            "{call}: {scenes:?}"
        );
    }
}

#[test]
fn a_move_stopped_before_the_copy_begins_keeps_the_scene_in_the_chapter() {
    for call in ["openat .grimoire-moving-0", "write .wros-pouring-"] {
        let Some(mut l) = Laptop::new("move") else {
            return;
        };
        l.disk_like = "plain";
        assert!(l.work(Some((call, 1))));
        let look = l.look();
        let scenes = look["folders"]["Documents/The Lamp"]["scenes"]
            .as_array()
            .unwrap();
        assert!(
            scenes.iter().any(|s| s["title"] == "Tide"
                && s["folder"] == "Harbour"
                && s["trash"] == false
                && s["text"].as_str().unwrap().contains("tide301 came in302")),
            "{call}: {scenes:?}"
        );
    }
}

/// The last step of a move: the scene is in its new place, and only the
/// hidden name it had meanwhile still has to go.
#[test]
fn a_move_stopped_at_its_last_step_leaves_no_second_scene_in_the_trash() {
    for drive in ["nfs", "plain"] {
        let Some(mut l) = Laptop::new("move") else {
            return;
        };
        l.disk_like = drive;
        assert!(l.work(Some(("unlink .~lock..grimoire-moving-0", 1))));
        let look = l.look();
        let scenes = look["folders"]["Documents/The Lamp"]["scenes"]
            .as_array()
            .unwrap();
        let there: Vec<_> = scenes
            .iter()
            .filter(|s| s["text"].as_str().unwrap().contains("tide301 came in302"))
            .collect();
        assert_eq!(there.len(), 1, "{drive}: {there:#?}");
        assert_eq!(there[0]["trash"], false, "{drive}");
    }
}

#[test]
fn a_scene_whose_move_stops_on_a_network_drive_keeps_its_words() {
    let Some(mut l) = Laptop::new("move") else {
        return;
    };
    l.disk_like = "plain";
    assert!(l.work(Some(("write .grimoire-moving-0", 1))));
    let look = l.look();
    let scenes = look["folders"]["Documents/The Lamp"]["scenes"]
        .as_array()
        .unwrap();
    let tide = scenes
        .iter()
        .find(|s| s["title"] == "Tide")
        .expect("the scene");
    let text = tide["text"].as_str().unwrap();
    assert!(
        text.contains("tide301 came in302"),
        "{text:?}, {}",
        look["open"]["msg"]
    );
}

/// The scene only gets another name. Halfway it has neither of the two, and the
/// next start takes what is left for a save of a scene that is gone.
#[test]
fn a_scene_whose_new_name_stops_on_a_network_drive_stays_in_its_chapter() {
    for drive in ["nfs", "plain"] {
        let Some(mut l) = Laptop::new("rename") else {
            return;
        };
        l.disk_like = drive;
        assert!(l.work(Some(("linkat 01-Harbour/.~lock.02-Lamp.md", 1))));
        let scenes = l.look()["folders"]["Documents/The Lamp"]["scenes"].clone();
        let scenes = scenes.as_array().unwrap().iter();
        let lamp: Vec<_> = scenes
            .filter(|s| s["text"].as_str().unwrap().contains("lamp201 went out202"))
            .map(|s| (&s["trash"], &s["folder"]))
            .collect();
        assert_eq!(lamp, [(&false.into(), &"Harbour".into())], "{drive}");
    }
}

/// The same drive, and a scene that is saved.
#[test]
fn a_scene_whose_save_stops_on_a_network_drive_keeps_its_words() {
    let Some(mut l) = Laptop::new("save") else {
        return;
    };
    l.disk_like = "plain";
    // The second time that this scene is saved.
    assert!(l.work(Some(("write 01-Harbour/02-Lamp.md", 2))));
    let look = l.look();
    let scenes = look["folders"]["Documents/The Lamp"]["scenes"]
        .as_array()
        .unwrap();
    let lamp = scenes
        .iter()
        .find(|s| s["title"] == "Lamp")
        .expect("the scene");
    let text = lamp["text"].as_str().unwrap();
    assert!(
        text.starts_with("first921 lamp201 went out202.")
            || text.starts_with("first921 second922 lamp201 went out202."),
        "{text:?}, {}",
        look["open"]["msg"]
    );
    assert!(text.contains("*nobody203* saw204 it."), "{text:?}");
}

/// *Bring back* the notes from Google Drive, and the power goes right after the
/// notes are in place. The books come later by themselves. The bookmarks and
/// the places in them don't.
#[test]
fn notes_that_come_back_bring_the_places_in_the_books_whenever_the_power_goes() {
    let Some(l) = Laptop::new("notes-back") else {
        return;
    };
    assert!(l.work(Some(("linkat reader/a.json", 1))));
    let look = l.look();
    let words = |name: &str| look["folders"][name]["notes"].to_string();
    assert!(words("Documents/Commonplace").contains("note801"));
    assert!(words("books").contains("pages about lamps805"));
    assert!(
        words("reader").contains("reading806"),
        "{}",
        words("reader")
    );
}
