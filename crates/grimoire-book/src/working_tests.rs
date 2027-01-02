use super::*;
use std::path::PathBuf;

/// An invented project: two chapters, a character, a note, and its settings.
pub(crate) fn project(dir: &Path) -> PathBuf {
    let root = dir.join("The Lamp");
    let put = |at: &str, text: &str| {
        let path = root.join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    put(
        "manuscript/01-Part/01-Harbour/01-Wren.md",
        "---\ntitle: Wren\nstatus: draft\n---\n\nWren lit the *old* lamp.\n\nIt went out again.\n",
    );
    put(
        "manuscript/01-Part/01-Harbour/02-Tide.md",
        "The tide was early.\n%% check the date %%\n\n***\n\nNobody came.\n",
    );
    put(
        "manuscript/01-Part/02-Storm/01-Night.md",
        "Rain on the roof.\r\n\r\nShe counted to nine.\r\n",
    );
    put(
        "characters/Wren.md",
        "---\nage: 34\n---\n\nKeeper of the lamp.\n",
    );
    put("notes/ideas/Later.md", "A ship with no lights.");
    put("project.toml", "title = \"The Lamp\"\n");
    put(".grimoire/days.txt", "2026-12-24 20 20\n");
    root
}

pub(crate) fn files(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in fs::read_dir(at).unwrap().flatten() {
            if e.path().is_dir() {
                walk(root, &e.path(), out);
            } else {
                let name = e
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                out.insert(name.replace('\\', "/"), fs::read(e.path()).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn taken(root: &Path) -> Book {
    let mut book = Book::new();
    book.take_in(&Reader::default().read(root).unwrap(), true)
        .unwrap();
    book
}

fn scene_ids(book: &Book) -> BTreeMap<String, String> {
    let s = book.state();
    let mut out = BTreeMap::new();
    for t in s.texts.values().filter(|t| !t.gone) {
        for (id, _) in t.scenes().1 {
            out.insert(s.scenes[id].file.clone(), id.to_string());
        }
    }
    out
}

/// The IDs of the paragraphs that say this.
fn id_of(book: &Book, words: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in book.state().texts.values() {
        let chars: Vec<char> = t.typst.chars().collect();
        for ((s, e), id) in crate::ids::spans(&chars).into_iter().zip(&t.ids) {
            if chars[s..e].iter().collect::<String>().contains(words) {
                out.push(id.clone());
            }
        }
    }
    out
}

fn change(root: &Path, at: &str, from: &str, to: &str) {
    let was = fs::read_to_string(root.join(at)).unwrap();
    assert!(was.contains(from), "{at}: {was}");
    fs::write(root.join(at), was.replace(from, to)).unwrap();
}

const WREN: &str = "manuscript/01-Part/01-Harbour/01-Wren.md";
const TIDE: &str = "manuscript/01-Part/01-Harbour/02-Tide.md";
const NIGHT: &str = "manuscript/01-Part/02-Storm/01-Night.md";

#[test]
fn a_book_gives_back_every_file_letter_for_letter() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let book = Book::read(&taken(&root).bytes().unwrap()).unwrap();
    let out = book.working();
    let before = files(&root);
    let mut all = 0;
    for (at, page) in out.prose() {
        assert_eq!(page.raw().as_bytes(), before[&at], "{at}");
        all += 1;
    }
    for (at, text) in &out.files {
        assert_eq!(text.as_bytes(), before[at], "{at}");
        all += 1;
    }
    assert_eq!(all, before.len());
}

/// The name a chapter was given is in the book file, and not only the tidied
/// one of its folder.
#[test]
fn a_chapter_keeps_its_name_as_it_was_typed() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let typed = "the lower-case tide";
    let parts = root.join("manuscript");
    let made = project::create_with(&parts, typed, true, &|_| Ok(())).unwrap();
    assert_ne!(made.file_name().unwrap(), typed);
    let book = Book::read(&taken(&root).bytes().unwrap()).unwrap();
    let at = made.join(FOLDER_TITLE_FILE);
    let name = at.strip_prefix(&root).unwrap().to_str().unwrap();
    let there = book.working().files;
    assert_eq!(there[name], fs::read_to_string(&at).unwrap());
    assert!(there[name].contains(typed));
}

#[test]
fn a_chapter_is_ordinary_typst_with_its_scenes_named() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let book = taken(&root);
    let s = book.state();
    let text = s
        .texts
        .values()
        .find(|t| t.place.ends_with("Harbour"))
        .unwrap();
    let ids = scene_ids(&book);
    let want = format!(
        "\n\n#scene(\"{}\")\n\nWren lit the _old_ lamp.\n\n\nIt went out again.\n\n\n\
         #scene(\"{}\")\n\nThe tide was early.\n\n#note[\\u{{20}}check the date\\u{{20}}]\n\n\n\
         #scene-break(\"***\")\n\n\nNobody came.\n",
        ids["01-Wren.md"], ids["02-Tide.md"]
    );
    assert_eq!(text.typst, want);
    assert!(text.ids.iter().all(|id| id.len() == 10));
    // A page is only its words. What's above them is kept beside.
    let wren = s
        .texts
        .values()
        .find(|t| t.kind == Kind::Page && t.place.contains("Wren"));
    assert!(!wren.unwrap().typst.contains("age"));
}

#[test]
fn nothing_new_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut book = taken(&root);
    let before = book.version();
    let now = Reader::default().read(&root).unwrap();
    assert_eq!(book.take_in(&now, true).unwrap(), Taken::default());
    assert_eq!(book.version(), before);
}

#[test]
fn a_word_changes_one_text_and_no_id() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut book = taken(&root);
    let before = book.state();
    change(&root, WREN, "lamp", "lantern");
    let now = Reader::default().read(&root).unwrap();
    let done = book.take_in(&now, true).unwrap();
    assert_eq!(done.texts.len(), 1);
    let after = book.state();
    for (id, t) in &before.texts {
        assert_eq!(t.ids, after.texts[id].ids);
    }
    assert_eq!(before.scenes, after.scenes);
}

#[test]
fn a_scene_that_moves_keeps_its_name_and_its_paragraphs() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    // Long enough to know again: a scene of seven words could be anybody's.
    let rest = "Nobody came down to the boats that morning, and nobody asked why.";
    change(&root, TIDE, "Nobody came.", rest);
    let mut book = taken(&root);
    let (scenes, tide) = (scene_ids(&book), id_of(&book, "tide was"));
    // Out of one chapter into the other, renamed, with one word changed.
    let to = "manuscript/01-Part/02-Storm/02-Early.md";
    fs::rename(root.join(TIDE), root.join(to)).unwrap();
    change(&root, to, "early", "very early");
    book.take_in(&Reader::default().read(&root).unwrap(), true)
        .unwrap();
    assert_eq!(scene_ids(&book)["02-Early.md"], scenes["02-Tide.md"]);
    assert_eq!(id_of(&book, "tide was"), tide);
    // The move is written down: the two chapters are judged together.
    assert_eq!(book.carried().len(), 1);
}

#[test]
fn paragraphs_that_change_places_keep_their_ids() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut book = taken(&root);
    let (lamp, out) = (id_of(&book, "lit the"), id_of(&book, "It went out"));
    change(
        &root,
        WREN,
        "Wren lit the *old* lamp.\n\nIt went out again.",
        "It went out again.\n\nWren lit the *old* lamp.",
    );
    book.take_in(&Reader::default().read(&root).unwrap(), true)
        .unwrap();
    assert_eq!(id_of(&book, "lit the"), lamp);
    assert_eq!(id_of(&book, "It went out"), out);
}

#[test]
fn chapters_that_are_renumbered_stay_the_same_chapters() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut book = taken(&root);
    let before = book.state();
    let part = root.join("manuscript/01-Part");
    fs::rename(part.join("02-Storm"), part.join("03-Storm")).unwrap();
    fs::rename(part.join("01-Harbour"), part.join("02-Harbour")).unwrap();
    fs::create_dir(part.join("01-Before")).unwrap();
    fs::write(part.join("01-Before/01-Sea.md"), "The sea.\n").unwrap();
    book.take_in(&Reader::default().read(&root).unwrap(), true)
        .unwrap();
    let after = book.state();
    for (id, t) in &before.texts {
        assert_eq!(t.typst, after.texts[id].typst, "{}", t.place);
        assert!(!after.texts[id].gone);
    }
    assert_eq!(after.texts.len(), before.texts.len() + 1);
}

#[test]
fn words_that_go_and_come_back_have_their_ids_again() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut book = taken(&root);
    let before = id_of(&book, "counted to nine");
    let go = |book: &mut Book| {
        book.take_in(&Reader::default().read(&root).unwrap(), true)
            .unwrap();
    };
    change(&root, NIGHT, "She counted to nine.", "");
    go(&mut book);
    assert!(id_of(&book, "counted to nine").is_empty());
    // Pasted into the other chapter.
    change(
        &root,
        TIDE,
        "Nobody came.",
        "Nobody came.\n\nShe counted to nine.",
    );
    go(&mut book);
    assert_eq!(id_of(&book, "counted to nine"), before);
    assert_eq!(book.carried().len(), 1);
    // A copy is a new paragraph.
    change(&root, NIGHT, "Rain", "She counted to nine.\r\n\r\nRain");
    go(&mut book);
    let now = id_of(&book, "counted to nine");
    assert_eq!(now.len(), 2);
    assert_ne!(now[0], now[1]);
}

#[test]
fn a_deleted_text_is_marked_and_can_come_back() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut book = taken(&root);
    let was = fs::read(root.join("notes/ideas/Later.md")).unwrap();
    fs::remove_file(root.join("notes/ideas/Later.md")).unwrap();
    book.take_in(&Reader::default().read(&root).unwrap(), true)
        .unwrap();
    let gone = |b: &Book| b.state().texts.values().filter(|t| t.gone).count();
    assert_eq!(gone(&book), 1);
    assert!(!book.working().pages.contains_key("notes/ideas/Later.md"));
    fs::write(root.join("notes/ideas/Later.md"), was).unwrap();
    book.take_in(&Reader::default().read(&root).unwrap(), true)
        .unwrap();
    let there = book.working();
    let page = &there.pages["notes/ideas/Later.md"];
    assert_eq!(page.raw(), "A ship with no lights.");
}

#[test]
fn a_name_changed_on_a_page_is_the_same_page() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut book = taken(&root);
    let page = |b: &Book, at: &str| {
        let s = b.state();
        s.texts.iter().find(|t| t.1.place == at).unwrap().0.clone()
    };
    let before = page(&book, "characters/Wren.md");
    fs::rename(
        root.join("characters/Wren.md"),
        root.join("characters/Ada.md"),
    )
    .unwrap();
    book.take_in(&Reader::default().read(&root).unwrap(), true)
        .unwrap();
    assert_eq!(page(&book, "characters/Ada.md"), before);
}

#[test]
fn what_isnt_text_is_named_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    fs::write(root.join("notes/Old.md"), b"caf\xe9").unwrap();
    let now = Reader::default().read(&root).unwrap();
    assert_eq!(
        now.left,
        [("notes/Old.md".into(), "not text in UTF-8".into())]
    );
    assert!(!now.pages.contains_key("notes/Old.md"));
}

#[cfg(unix)]
#[test]
fn a_pipe_is_named_and_never_waited_for() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let pipe = root.join("notes/Waiting.md");
    let mut mkfifo = std::process::Command::new("mkfifo");
    assert!(mkfifo.arg(&pipe).status().unwrap().success());
    let (say, said) = std::sync::mpsc::channel();
    // Whoever opens a pipe waits until somebody writes in it.
    std::thread::spawn(move || say.send(Reader::default().read(&root)));
    let now = said.recv_timeout(std::time::Duration::from_secs(20));
    let now = now.expect("it still waits for the pipe").unwrap();
    let left = ("notes/Waiting.md", "isn't an ordinary file");
    assert_eq!(now.left, [(left.0.to_string(), left.1.to_string())]);
    assert_eq!(now.pages.len(), 2);
}

/// What stands behind a link isn't the project's.
#[cfg(unix)]
#[test]
fn a_linked_folder_is_named_and_never_read() {
    use std::os::unix::fs::symlink;
    let link = |at: &str| (at.to_string(), "a link to somewhere else".to_string());
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    for at in ["notes", ".grimoire"] {
        let away = dir.path().join(at.trim_start_matches('.'));
        fs::rename(root.join(at), &away).unwrap();
        symlink(&away, root.join(at)).unwrap();
    }
    let sources = dir.path().join("sources.json");
    fs::write(&sources, "[]").unwrap();
    symlink(&sources, root.join("sources.json")).unwrap();
    let mut now = Reader::default().read(&root).unwrap();
    now.left.sort();
    assert_eq!(
        now.left,
        [link(".grimoire"), link("notes"), link("sources.json")]
    );
    let pages: Vec<&String> = now.pages.keys().collect();
    assert_eq!(pages, ["characters/Wren.md"]);
    let files: Vec<&String> = now.files.keys().collect();
    assert_eq!(files, ["project.toml"]);
    // Without its manuscript nobody could tell what was deleted.
    let away = dir.path().join("manuscript");
    fs::rename(root.join("manuscript"), &away).unwrap();
    symlink(&away, root.join("manuscript")).unwrap();
    assert!(Reader::default().read(&root).is_err());
}

/// Any file at all, with any line ends and any front matter.
#[test]
fn any_file_comes_back_as_it_was() {
    for raw in [
        "",
        "\n",
        "\n\n\n",
        "One",
        "One\n",
        "\n\nOne\n\n\nTwo\n\n",
        "---\n---\n",
        "---\n---\n\n\n\nOne\n",
        "---\ntitle: a\n---\nOne",
        "---\r\ntitle: a\r\n---\r\n\r\nOne\r\n",
        "One\r\nTwo\nThree\r\n",
        "---\nnot closed\n",
        "#scene(\"abcdefghij\")\n",
        "```typst\n#scene(\"abcdefghij\")\n```\n",
        "```\n#scene(\"abcdefghij\")\n```\n",
        "\u{feff}One\n",
        "One\rTwo\n",
        "```\ncode\n\nmore\n```\n",
        "  leading\n\ttabs\t\n",
    ] {
        let page = Page::of("a.md", raw);
        assert_eq!(page.raw(), raw, "{raw:?} {page:?}");
        // And the same inside a chapter, between two others.
        let scene = |file: &str, raw| Page::of(file, raw);
        let there = Working {
            folders: vec![Folder {
                place: "manuscript/01-A".into(),
                scenes: vec![
                    scene("01.md", "Before."),
                    scene("02.md", raw),
                    scene("03.md", raw),
                ],
            }],
            ..Working::default()
        };
        let mut book = Book::new();
        book.take_in(&there, true).unwrap();
        let now = book.working();
        for (a, b) in now.folders[0].scenes.iter().zip(&there.folders[0].scenes) {
            assert_eq!(a.raw(), b.raw(), "{raw:?}");
        }
        assert_eq!(now.folders[0].scenes.len(), 3, "{raw:?}");
    }
}

#[test]
fn sources_may_be_bigger_than_the_other_small_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let most = 4 * 1024 * 1024;
    let big = |at: &str| (at.to_string(), "too big for the book".to_string());
    fs::write(root.join("sources.json"), " ".repeat(most)).unwrap();
    fs::write(root.join("dictionary.txt"), " ".repeat(most / 4 + 1)).unwrap();
    let now = Reader::default().read(&root).unwrap();
    let there = now.files.get("sources.json").map(String::len);
    assert_eq!(there, Some(most));
    assert_eq!(now.left, [big("dictionary.txt")]);
    fs::write(root.join("sources.json"), " ".repeat(most + 1)).unwrap();
    let mut now = Reader::default().read(&root).unwrap();
    assert!(!now.files.contains_key("sources.json"));
    now.left.sort();
    assert_eq!(now.left, [big("dictionary.txt"), big("sources.json")]);
}

#[cfg(unix)]
#[test]
fn small_files_nobody_can_look_at_just_now_arent_gone() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let (at, away) = (root.join(".grimoire"), dir.path().join("away"));
    fs::create_dir_all(&at).unwrap();
    fs::rename(&at, &away).unwrap();
    std::os::unix::fs::symlink(&at, &at).unwrap();
    assert!(Reader::default().read(&root).is_err());
    fs::remove_file(&at).unwrap();
    // One that isn't there says nothing.
    assert!(Reader::default().read(&root).is_ok());
}

/// Source that can't be read yet waits in the scene and in the book, and the
/// words around it stay ordinary words.
#[test]
fn source_that_cant_be_read_stays_one_block_in_the_book() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let page = |typst: &str| Page {
        details: Scene::default(),
        typst: typst.to_string(),
    };
    let raw = page("She _was_ tired.\n\n*wor\n\nYes.\n").raw();
    assert_eq!(raw, "She *was* tired.\n```typst\n*wor\n```\nYes.\n");
    let book = taken(&root);
    let at = book.working().prose().keys().next().unwrap().clone();
    fs::write(root.join(&at), &raw).unwrap();
    let book = taken(&root);
    let now = book.working();
    let page = now.prose()[&at];
    assert_eq!(page.raw(), raw);
    assert!(
        page.typst.starts_with("She _was_ tired.\n\n#md("),
        "{}",
        page.typst
    );
    assert!(page.typst.ends_with(")\n\nYes.\n"));
}

#[test]
fn r2_a_missing_root_is_not_an_empty_project() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut r = Reader::default();
    r.read(&root).unwrap();
    fs::rename(&root, dir.path().join("away")).unwrap();
    assert!(r.read(&root).is_err());
}

#[test]
fn r2_a_file_back_at_an_old_path_has_its_own_words() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let path = root.join("notes/ideas/Later.md");
    let put = |words: &str| {
        fs::write(&path, words).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
    };
    let mut reader = Reader::default();
    put("Rain.");
    reader.read(&root).unwrap();
    fs::remove_file(&path).unwrap();
    reader.read(&root).unwrap();
    put("Wind.");
    assert_eq!(
        reader.read(&root).unwrap().pages["notes/ideas/Later.md"].raw(),
        "Wind."
    );
}

#[test]
fn r3_the_last_scene_keeps_its_line_end() {
    let dir = tempfile::tempdir().unwrap();
    let mut book = taken(&project(dir.path()));
    let before = book.state();
    let (id, chapter) = before
        .texts
        .iter()
        .find(|(_, t)| t.place.ends_with("Harbour"))
        .unwrap();
    book.take_copy(id, &chapter.typst).unwrap();
    assert_eq!(book.state(), before);
}

thread_local! {
    pub(super) static BEFORE_SMALL: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

#[cfg(unix)]
#[test]
fn r3_a_replaced_small_file_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    fs::write(root.join("outside"), "Other words").unwrap();
    BEFORE_SMALL.with(|hook| {
        hook.set(Some(|path| {
            fs::remove_file(path).unwrap();
            std::os::unix::fs::symlink("outside", path).unwrap();
        }));
    });
    assert!(Reader::default().read(&root).is_err());
}

#[cfg(unix)]
#[test]
fn r4_replaced_small_file_parent_cannot_supply_words() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    fs::remove_file(root.join("project.toml")).unwrap();
    fs::write(dir.path().join("days.txt"), "Other words").unwrap();
    BEFORE_SMALL.with(|hook| {
        hook.set(Some(|path| {
            let parent = path.parent().unwrap();
            fs::rename(parent, parent.with_file_name("saved")).unwrap();
            std::os::unix::fs::symlink("..", parent).unwrap();
        }));
    });
    assert!(Reader::default().read(&root).is_err());
}

thread_local! {
    pub(super) static BEFORE_NOTES: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

#[cfg(unix)]
#[test]
fn r4_replaced_notes_folder_cannot_supply_words() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    fs::create_dir(dir.path().join("outside")).unwrap();
    fs::write(dir.path().join("outside/words.md"), "Other words").unwrap();
    BEFORE_NOTES.with(|hook| {
        hook.set(Some(|root| {
            fs::rename(root.join("notes"), root.join("saved")).unwrap();
            std::os::unix::fs::symlink("../outside", root.join("notes")).unwrap();
        }));
    });
    assert!(Reader::default().read(&root).is_err());
}
#[test]
fn numbered_lists_round_trip_through_a_saved_project() {
    use crate::working::{Folder, Page, Working};

    let words = "7. An older list\n8. Another item\n1. First\nA pause\n24. December\n2. Second\n1984. That was the year";
    let mut book = crate::Book::new();
    let now = Working {
        folders: vec![Folder {
            place: "manuscript/01-Rain".into(),
            scenes: vec![Page::of("01-Scene.md", words)],
        }],
        ..Working::default()
    };
    book.take_in(&now, false).unwrap();
    let opened = crate::Book::read(&book.bytes().unwrap()).unwrap().working();
    let page = &opened.folders[0].scenes[0];
    assert_eq!(page.raw(), words);
    assert!(
        !page
            .typst
            .lines()
            .any(|l| l.starts_with("24. ") || l.starts_with("7. "))
    );
    assert!(page.typst.lines().any(|l| l == "2. Second"));
}

#[test]
fn r5_one_reader_can_read_two_projects_with_equal_file_stats() {
    let mut reader = Reader::default();
    for words in ["Waves.", "Cloud."] {
        let dir = tempfile::tempdir().unwrap();
        let root = project(dir.path());
        let at = "notes/ideas/Later.md";
        let path = root.join(at);
        fs::write(&path, words).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        assert_eq!(reader.read(&root).unwrap().pages[at].raw(), words);
    }
}

#[test]
fn r7_replaced_project_and_page_with_old_times_have_new_words() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let mut reader = Reader::default();
    let at = "notes/ideas/Later.md";
    for words in ["Rain.", "Wind.", "Snow."] {
        if words == "Wind." {
            fs::rename(&root, dir.path().join("before")).unwrap();
            project(dir.path());
        }
        let path = root.join(at);
        fs::rename(&path, root.join("previous")).unwrap();
        fs::write(&path, words).unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        assert_eq!(reader.read(&root).unwrap().pages[at].raw(), words);
    }
}

#[test]
fn r7_equal_paragraphs_keep_both_ids_on_undo() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let path = root.join("notes/ideas/Later.md");
    let words = "Start.\n\nYes.\n\nYes.\n\nEnd.";
    fs::write(&path, words).unwrap();
    let mut book = taken(&root);
    let ids = id_of(&book, "Yes.");
    assert_eq!(ids.len(), 2);
    for raw in ["Start.\n\nEnd.", words] {
        fs::write(&path, raw).unwrap();
        book.take_in(&Reader::default().read(&root).unwrap(), true)
            .unwrap();
    }
    assert_eq!(id_of(&book, "Yes."), ids);
}

#[test]
fn r7_page_copy_keeps_its_leading_breaks() {
    let dir = tempfile::tempdir().unwrap();
    let root = project(dir.path());
    let at = "notes/ideas/Later.md";
    let mut now = Reader::default().read(&root).unwrap();
    now.pages.get_mut(at).unwrap().typst = "\n\nAlpha".into();
    let mut book = Book::new();
    book.take_in(&now, true).unwrap();
    let state = book.state();
    let (id, page) = state.texts.iter().find(|(_, t)| t.place == at).unwrap();
    book.take_copy(id, &page.typst).unwrap();
    assert_eq!(book.working().pages[at].typst, "\n\nAlpha");
}
