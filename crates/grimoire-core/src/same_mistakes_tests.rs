//! Kinds of fault that had been found before, each in a place that was passed by.
#![allow(clippy::unwrap_used)]

use crate::project::{self, Kind, Project};
use crate::{atomic, recovery};
use std::fs;
use std::path::{Path, PathBuf};

/// No program has this number, so what it began is a thing of the past.
const GONE: &str = "999999999";

fn book(scenes: &[(&str, &str)]) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("project.toml"), "title = \"The Lamp\"\n").unwrap();
    for (at, words) in scenes {
        let path = d.path().join(at);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, words).unwrap();
    }
    d
}

/// Every scene's file and words, as the outline has them.
fn outline(root: &Path) -> Vec<(String, String)> {
    let p = Project::load(root).unwrap();
    let scenes = p.nodes.iter().filter(|n| n.kind == Kind::Scene);
    scenes
        .map(|n| {
            let at = n.path.strip_prefix(root).unwrap();
            (at.to_string_lossy().into_owned(), n.body.clone())
        })
        .collect()
}

/// As the app does it when a project opens.
fn open(root: &Path) -> Project {
    project::restore_stranded(root);
    let p = Project::load(root).unwrap();
    recovery::adopt_interrupted_saves(&p);
    Project::load(root).unwrap()
}

/// A receipt, as the program that was stopped left it.
#[cfg(target_os = "linux")]
fn left_behind(receipt: PathBuf) {
    let name = receipt.file_name().unwrap().to_str().unwrap();
    let name = name.replacen(&std::process::id().to_string(), GONE, 1);
    fs::rename(&receipt, receipt.with_file_name(name)).unwrap();
}

/// exFAT and FAT have no numbers for their files. Linux makes them up each
/// time the stick is plugged in, so nothing has the one it had.
#[cfg(target_os = "linux")]
fn plug_in_again(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            plug_in_again(&path);
        } else {
            let new = path.with_extension("again");
            fs::copy(&path, &new).unwrap();
            fs::rename(new, path).unwrap();
        }
    }
}

/// The stick is pulled out while WrOS swaps the old words for the new by hand.
#[cfg(target_os = "linux")]
fn stopped_in_a_save(root: &Path) -> PathBuf {
    let scene = root.join("manuscript/01-One/01-Tide.md");
    let old = scene.with_file_name(format!(".~lock.01-Tide.md.{GONE}.1.tmp"));
    let new = scene.with_file_name(format!(".~lock.01-Tide.md.{GONE}.0.tmp"));
    fs::write(new, "The tide went out again.\n").unwrap();
    left_behind(atomic::record_displacement(&scene, &old).unwrap().unwrap());
    fs::rename(&scene, old).unwrap();
    scene
}

#[cfg(target_os = "linux")]
#[test]
fn a_scene_is_in_its_chapter_once_the_stick_is_plugged_in_again() {
    for again in [false, true] {
        let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
        let scene = stopped_in_a_save(d.path());
        if again {
            plug_in_again(d.path());
        }
        let p = open(d.path());
        assert!(
            p.nodes.iter().any(|n| n.path == scene),
            "plugged in again: {again}, and the outline has {:?}",
            outline(d.path())
        );
    }
}

/// The power goes while a scene comes back out of a chapter in the Trash.
#[test]
fn a_scene_on_its_way_out_of_a_trashed_chapter_isnt_lost() {
    let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
    let root = d.path().canonicalize().unwrap();
    let chapter = project::trash(&root, &root.join("manuscript/01-One")).unwrap();
    let moving = chapter.join(format!("{}0-{GONE}-01-Tide.md", project::MOVING));
    fs::rename(chapter.join("01-Tide.md"), moving).unwrap();
    assert_eq!(
        project::restore_stranded(&root),
        [chapter.join("01-Tide.md")]
    );
}

/// The same for a scene that is a link, on a drive that can't check and rename
/// in one step.
#[cfg(target_os = "linux")]
#[test]
fn a_linked_scene_comes_back_after_a_move_that_stopped() {
    for published in [false, true] {
        let d = book(&[("elsewhere/Tide.md", "The tide went out.\n")]);
        let root = d.path().canonicalize().unwrap();
        fs::create_dir(root.join("manuscript")).unwrap();
        let scene = root.join("manuscript/01-Tide.md");
        let to = root.join("manuscript/02-Tide.md");
        let words = root.join("elsewhere/Tide.md");
        std::os::unix::fs::symlink(&words, &scene).unwrap();
        let waiting = scene.with_file_name(format!(".~lock.01-Tide.md.{GONE}.1.tmp"));
        let log = atomic::record_displacement_to(&scene, &waiting, Some(&to));
        left_behind(log.unwrap().unwrap());
        fs::rename(&scene, &waiting).unwrap();
        if published {
            std::os::unix::fs::symlink(&words, &to).unwrap();
        }
        project::restore_stranded(&root);
        let mut all: Vec<_> = (fs::read_dir(root.join("manuscript")).unwrap())
            .map(|e| e.unwrap().path())
            .collect();
        all.sort();
        assert_eq!(all, [if published { to } else { scene }]);
        assert_eq!(fs::read_link(&all[0]).unwrap(), words);
    }
}

/// A drive with neither links nor a careful rename: the words are written into
/// the new name, and the power goes halfway.
#[cfg(target_os = "linux")]
fn stopped_in_a_copy(root: &Path) -> PathBuf {
    let scene = root.join("manuscript/01-One/01-Tide.md");
    let whole = scene.with_file_name(format!(".~lock.01-Tide.md.{GONE}.0.tmp"));
    fs::write(&whole, "The tide went out, and nobody came.\n").unwrap();
    fs::write(&scene, "The tide went out").unwrap();
    // `atomic::record_pour`'s own words.
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
    let which = |p: &Path| fs::metadata(p).map(|m| (m.dev(), m.ino())).unwrap();
    let receipt = serde_json::json!({
        "from": whole.canonicalize().unwrap().as_os_str().as_bytes(),
        "to": b"01-Tide.md",
        "source": which(&whole),
        "target": which(&scene),
    });
    let receipt = receipt.to_string();
    let log = scene.with_file_name(format!(".wros-pouring-{GONE}-aB3dEf"));
    fs::write(log, receipt).unwrap();
    scene
}

#[cfg(target_os = "linux")]
#[test]
fn a_scene_is_whole_once_its_stick_is_plugged_in_again() {
    for again in [false, true] {
        let d = book(&[("manuscript/01-One/02-Wren.md", "Wren woke.\n")]);
        let scene = stopped_in_a_copy(d.path());
        if again {
            plug_in_again(d.path());
        }
        open(d.path());
        assert_eq!(
            fs::read_to_string(scene).unwrap(),
            "The tide went out, and nobody came.\n",
            "plugged in again: {again}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_scene_is_whole_when_the_project_is_somewhere_else_by_then() {
    for elsewhere in [false, true] {
        let d = book(&[("manuscript/01-One/02-Wren.md", "Wren woke.\n")]);
        let scene = stopped_in_a_copy(d.path());
        let new = tempfile::tempdir().unwrap();
        let (root, scene) = if elsewhere {
            let root = new.path().join("The Lamp");
            fs::rename(d.path(), &root).unwrap();
            let scene = root.join(scene.strip_prefix(d.path()).unwrap());
            (root, scene)
        } else {
            (d.path().to_owned(), scene)
        };
        open(&root);
        assert_eq!(
            fs::read_to_string(scene).unwrap(),
            "The tide went out, and nobody came.\n",
            "the project has moved: {elsewhere}"
        );
    }
}

/// On a drive that can't check and rename in one step and gives a file one
/// name only, a scene steps aside before it gets its new name. The power goes
/// in between, before anything of the new name is on the disk.
#[cfg(target_os = "linux")]
#[test]
fn a_scene_keeps_its_chapter_when_the_power_goes_during_a_rename() {
    thread_local! {
        static LEFT: std::cell::RefCell<Option<tempfile::TempDir>> =
            const { std::cell::RefCell::new(None) };
    }
    let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
    let chapter = d.path().join("manuscript/01-One");
    let _back = atomic::drive::that_cant(atomic::drive::Cant {
        swap: true,
        claim: true,
        link: true,
        ..Default::default()
    });
    atomic::drive::when_claimed(|to| {
        let left = book(&[("manuscript/01-One/02-Wren.md", "Wren woke.\n")]);
        for entry in fs::read_dir(to.parent().unwrap()).unwrap().flatten() {
            let name = entry.file_name().into_string().unwrap();
            if entry.path() != to && !name.starts_with(".wros-pouring-") {
                // The program that made the note is no more.
                let me = format!(".wros-displaced-{}-", std::process::id());
                let name = name.replace(&me, &format!(".wros-displaced-{GONE}-"));
                let copy = left.path().join("manuscript/01-One").join(name);
                fs::copy(entry.path(), copy).unwrap();
            }
        }
        LEFT.set(Some(left));
    });
    atomic::publish_new(&chapter.join("01-Tide.md"), &chapter.join("01-Ebb.md")).unwrap();
    let names: Vec<_> = fs::read_dir(&chapter).unwrap().flatten().collect();
    assert_eq!(names.len(), 1, "nothing is left behind: {names:?}");
    let left = LEFT.take().unwrap();
    open(left.path());
    assert_eq!(
        outline(left.path()),
        [
            (
                "manuscript/01-One/01-Tide.md".into(),
                "The tide went out.\n".into()
            ),
            ("manuscript/01-One/02-Wren.md".into(), "Wren woke.\n".into()),
        ]
    );
}

/// `Letter (from Dad).md` is the writer's own already. So is this.
#[test]
fn a_scene_named_for_a_letter_from_ada_in_june_is_the_writers_own() {
    let d = book(&[
        ("manuscript/01-One/01-Letter (from Dad).md", "Dear Wren.\n"),
        (
            "manuscript/01-One/02-Letter (from Ada, June 1944).md",
            "The lamp is out.\n",
        ),
    ]);
    let p = Project::load(d.path()).unwrap();
    let scenes: Vec<_> = (p.nodes.iter().filter(|n| n.kind == Kind::Scene)).collect();
    assert_eq!(scenes.len(), 2);
    for n in scenes {
        assert_eq!(n.copy_of, None, "{}", n.path.display());
    }
}

/// A scene another program put at the new scene's name in the same moment.
#[test]
fn a_new_scene_never_takes_the_place_of_one_that_came_just_now() {
    let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
    crate::sync::BEFORE_PUBLISH.with(|cb| {
        cb.set(Some(|p| {
            fs::write(p, "Written on the other laptop.\n").unwrap()
        }))
    });
    let made = project::create(&d.path().join("manuscript/01-One"), "Wren", false);
    crate::sync::BEFORE_PUBLISH.take();
    assert!(
        outline(d.path())
            .iter()
            .any(|(_, words)| words.contains("Written on the other laptop.")),
        "create said {made:?}, and the outline has {:?}",
        outline(d.path())
    );
}

/// "Never two names that differ only by capitals or accents": a Mac, Windows
/// and Google Drive's own program have room for one of them.
#[test]
fn a_note_comes_back_from_the_trash_beside_no_name_that_clashes() {
    let d = book(&[("notes/Wren.md", "She keeps the lamp.\n")]);
    let notes = d.path().join("notes");
    let went = project::trash(d.path(), &notes.join("Wren.md")).unwrap();
    fs::write(notes.join("wren.md"), "The bird.\n").unwrap();
    let back = project::restore(d.path(), &went).unwrap();
    let name = back.file_name().unwrap().to_str().unwrap();
    assert_eq!(crate::names::clash(&notes, name, Some(&back)), None);
}

/// Nothing can be given a history on such a drive. It shouldn't fill up with
/// hidden copies nobody is shown either.
#[test]
fn a_drive_that_cant_keep_history_isnt_filled_with_hidden_copies() {
    use crate::history;
    let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
    let scene = d.path().join("manuscript/01-One/01-Tide.md");
    let _back = atomic::drive::that_cant(atomic::drive::Cant {
        claim: true,
        link: true,
        ..Default::default()
    });
    for minute in 0..20 {
        let words = format!("The tide went out {minute} times.\n");
        let _ = history::snapshot(d.path(), &scene, &words, Some(history::GAP));
    }
    let kept = fs::read_dir(history::dir_for(d.path(), &scene))
        .unwrap()
        .count();
    assert!(
        kept <= 1,
        "{kept} files, and the history has {}",
        history::versions(d.path(), &scene).len()
    );
}

/// Every other change to the project's settings file looks once more before it
/// saves. Moving a section in the outline is one too.
#[test]
fn moving_a_section_keeps_settings_that_came_just_now() {
    let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
    crate::sync::BEFORE_PUBLISH.with(|cb| {
        cb.set(Some(|p| {
            fs::write(p, "title = \"The Lamp\"\nauthor = \"Ada Reed\"\n").unwrap()
        }))
    });
    let said = project::save_section_order(d.path(), &[project::Area::Notes]);
    crate::sync::BEFORE_PUBLISH.take();
    let now = fs::read_to_string(d.path().join("project.toml")).unwrap();
    assert!(now.contains("Ada Reed"), "it said {said:?}, and has {now}");
}

/// A Word draft's footnotes come along into the scene that has them. In a
/// Markdown one they usually stand together at the end.
#[test]
fn a_footnote_at_the_end_of_a_markdown_draft_goes_with_its_scene() {
    let d = tempfile::tempdir().unwrap();
    let draft = d.path().join("lamp.md");
    let text = "# Chapter One\n\nThe tide[^1] went out.\n\n\
                # Chapter Two\n\nWren woke.\n\n[^1]: It was a low one.\n";
    fs::write(&draft, text).unwrap();
    let draft = crate::import::read(&draft).unwrap();
    let chapters = &draft.shape.parts[0].chapters;
    let bodies: Vec<&str> = (chapters.iter().flat_map(|c| &c.scenes))
        .map(|s| &*s.body)
        .collect();
    assert!(
        bodies[0].contains("[^1]: It was a low one."),
        "the scenes are {bodies:?}"
    );
}

/// "every word lands somewhere", says the help.
#[test]
fn the_synopsis_of_a_markdown_draft_lands_somewhere() {
    let d = tempfile::tempdir().unwrap();
    let draft = d.path().join("lamp.md");
    let text = "---\ntitle: The Lamp\nsynopsis: Wren keeps a lamp for the ships.\n---\n\n\
                # Chapter One\n\nThe tide went out.\n";
    fs::write(&draft, text).unwrap();
    let draft = crate::import::read(&draft).unwrap();
    let all = format!("{draft:?}");
    assert!(all.contains("Wren keeps a lamp for the ships."), "{all}");
}

/// The power goes after the scene has its new name, and before its dated
/// copies have it too. Words that waited for recovery are found again then.
#[test]
fn a_renamed_scene_keeps_its_dated_copies_when_the_power_goes() {
    use crate::history;
    let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
    let scene = d.path().join("manuscript/01-One/01-Tide.md");
    history::snapshot(d.path(), &scene, "The tide was high.\n", None).unwrap();
    // The app calls `history::follow_all` once this is done.
    let new = project::rename(&scene, "Ebb").unwrap();
    open(d.path());
    assert_eq!(history::versions(d.path(), &new).len(), 1);
}

/// Nobody has to ask for it: whatever moves a scene takes its dated copies too.
#[test]
fn dated_copies_go_wherever_their_scene_goes() {
    use crate::history;
    let d = book(&[
        ("manuscript/01-One/01-Tide.md", "The tide went out.\n"),
        ("manuscript/01-One/02-Wren.md", "Wren woke.\n"),
    ]);
    let root = d.path();
    let one = root.join("manuscript/01-One");
    let (tide, wren) = (one.join("01-Tide.md"), one.join("02-Wren.md"));
    history::snapshot(root, &tide, "The tide was high.\n", None).unwrap();
    history::snapshot(root, &wren, "Wren slept.\n", None).unwrap();
    let kept = |scene: &Path| -> Vec<String> {
        let all = history::versions(root, scene);
        all.into_iter().map(|v| v.text).collect()
    };

    let swap = [(tide.clone(), wren.clone()), (wren.clone(), tide.clone())];
    project::apply_moves(root, &swap, false).unwrap();
    assert_eq!(kept(&wren), ["The tide was high.\n"], "after a swap");
    assert_eq!(kept(&tide), ["Wren slept.\n"], "after a swap");

    let folder = project::rename(&one, "First").unwrap();
    let wren = folder.join("02-Wren.md");
    assert_eq!(
        kept(&wren),
        ["The tide was high.\n"],
        "in a renamed chapter"
    );

    let gone = project::trash(root, &wren).unwrap();
    assert_eq!(kept(&gone), ["The tide was high.\n"], "in the Trash");
    let back = project::restore(root, &gone).unwrap();
    assert_eq!(kept(&back), ["The tide was high.\n"], "back from the Trash");
}

/// Its name was another scene's once, and that one was deleted outside WrOS.
#[test]
fn a_scene_with_no_dated_copies_takes_over_nobody_elses() {
    use crate::history;
    let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
    let scene = d.path().join("manuscript/01-One/01-Tide.md");
    let other = d.path().join("manuscript/01-One/01-Ebb.md");
    history::snapshot(d.path(), &other, "Wren slept.\n", None).unwrap();
    let new = project::rename(&scene, "Ebb").unwrap();
    assert_eq!(new, other);
    let kept = history::versions(d.path(), &new);
    assert!(kept.is_empty(), "{kept:?}");
}

/// Many network drives can't check a name and take it in one step, and some
/// have no locks and no second names either.
fn network_drives() -> [atomic::drive::Cant; 2] {
    let nfs = atomic::drive::Cant {
        swap: true,
        claim: true,
        ..Default::default()
    };
    let plain = atomic::drive::Cant {
        link: true,
        lock: true,
        ..nfs
    };
    [nfs, plain]
}

#[test]
fn chapters_move_on_a_network_drive_with_all_thats_theirs() {
    for cant in network_drives() {
        let d = book(&[
            ("manuscript/01-One/01-Tide.md", "The tide went out.\n"),
            ("manuscript/02-Two/01-Wren.md", "Wren woke.\n"),
        ]);
        let _back = atomic::drive::that_cant(cant);
        let root = d.path();
        let ms = root.join("manuscript");
        let tide = ms.join("01-One/01-Tide.md");
        assert!(crate::history::snapshot(root, &tide, "The tide came in.\n", None).unwrap());
        let moves = [
            (ms.join("01-One"), ms.join("02-One")),
            (ms.join("02-Two"), ms.join("01-Two")),
        ];
        project::apply_moves(root, &moves, false).unwrap();
        let done = crate::rename::rename_with_dictionary(&ms.join("02-One"), "Harbour", &|_| false);
        let chapter = done.unwrap().to;
        let moved = [
            ("manuscript/01-Two/01-Wren.md", "Wren woke.\n"),
            ("manuscript/02-Harbour/01-Tide.md", "The tide went out.\n"),
        ]
        .map(|(at, words)| (at.to_string(), words.to_string()));
        assert_eq!(outline(root), moved);
        let went = project::trash(root, &chapter).unwrap();
        assert!(went.join("01-Tide.md").exists() && !chapter.exists());
        assert_eq!(project::restore(root, &went).unwrap(), chapter);
        assert_eq!(outline(root), moved);
        let versions = crate::history::versions(root, &chapter.join("01-Tide.md"));
        assert_eq!(versions.len(), 1);
        assert!(project::restore_stranded(root).is_empty());
    }
}

/// The name it had rides along, so it finds its way back.
#[test]
fn a_chapter_whose_move_was_cut_off_on_a_network_drive_comes_back() {
    for cant in network_drives() {
        let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
        let _back = atomic::drive::that_cant(cant);
        let ms = d.path().join("manuscript");
        let waiting = ms.join(format!("{}0-{GONE}-01-One", project::MOVING));
        fs::rename(ms.join("01-One"), waiting).unwrap();
        open(d.path());
        assert_eq!(
            outline(d.path()),
            [(
                "manuscript/01-One/01-Tide.md".into(),
                "The tide went out.\n".into()
            )]
        );
    }
}

/// Another computer takes the name right after WrOS saw that it was free.
#[test]
fn a_chapter_never_takes_the_place_of_what_came_just_now() {
    fn file(to: &Path) {
        if to.ends_with("03-One") {
            fs::write(to, "Theirs.\n").unwrap();
        } else {
            atomic::drive::when_claimed(file);
        }
    }
    fn folder(to: &Path) {
        if to.ends_with("03-One") {
            fs::create_dir(to).unwrap();
            fs::write(to.join("01-Gull.md"), "Theirs.\n").unwrap();
        } else {
            atomic::drive::when_claimed(folder);
        }
    }
    for (other, at) in [(file as fn(&Path), ""), (folder, "01-Gull.md")] {
        let d = book(&[("manuscript/01-One/01-Tide.md", "The tide went out.\n")]);
        let ms = d.path().join("manuscript");
        let _back = atomic::drive::that_cant(network_drives()[0]);
        atomic::drive::when_claimed(other);
        let to = ms.join("03-One");
        let moves = [(ms.join("01-One"), to.clone())];
        let error = project::apply_moves(d.path(), &moves, false).unwrap_err();
        let error = format!("{error:#}");
        assert!(error.contains("already something called 03-One"), "{error}");
        let theirs = if at.is_empty() { to } else { to.join(at) };
        assert_eq!(fs::read(theirs).unwrap(), b"Theirs.\n");
        assert_eq!(
            fs::read(ms.join("01-One/01-Tide.md")).unwrap(),
            b"The tide went out.\n"
        );
        assert!(project::restore_stranded(d.path()).is_empty());
    }
}
