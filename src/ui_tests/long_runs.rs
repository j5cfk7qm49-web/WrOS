//! What the long runs of `player.rs` and `tests/stop-anywhere` found on the
//! desk, each in its fewest steps. Every test here fails until its fault is
//! fixed.

use super::player_faults::{open_all, outline, pick, small};
use super::*;
use crate::palette::Action;

/// A scene goes to the Trash, and then the part it was in. The chapter is
/// brought back out of that part, and then the scene. The scene isn't in its
/// chapter: a second part and a second chapter are made for it, with the same
/// names.
#[test]
fn a_scene_comes_back_to_its_chapter_when_that_came_back_first() {
    let scenes = [("Lamp", "It burned."), ("Ferry", "It left.")];
    let mut d = small("back-after", &scenes);
    for title in ["Ferry", "Part One"] {
        pick(&mut d, title, 0);
        d.keys(&[KeyCode::Char('d'), KeyCode::Char('y')]);
        open_all(&mut d);
    }
    pick(&mut d, "Rain", 0);
    d.key(KeyCode::Char('u'));
    open_all(&mut d);
    assert_eq!(outline(&d), ["Rain", "Lamp"]);
    pick(&mut d, "Ferry", 0);
    d.key(KeyCode::Char('u'));
    open_all(&mut d);
    assert_eq!(outline(&d), ["Rain", "Lamp", "Ferry"]);
}

/// The manuscript has only scenes, and no chapter yet. They press `c` for the
/// first one. Its folder is made beside the manuscript and not in it, so the
/// outline never shows it, and "n adds a scene to it" isn't so.
#[test]
fn the_first_chapter_beside_loose_scenes_is_in_the_manuscript() {
    let root = book("first-chapter", true);
    let manuscript = root.join("manuscript");
    fs::remove_dir_all(&manuscript).unwrap();
    fs::create_dir_all(&manuscript).unwrap();
    let words = "---\ntitle: \"Lamp\"\n---\n\nIt burned.\n";
    fs::write(manuscript.join("01-Lamp.md"), words).unwrap();
    let mut d = Desk::open(root.clone(), 100, 40);
    pick(&mut d, "Lamp", 0);
    d.key(KeyCode::Char('c'));
    d.typed("Rain");
    d.key(KeyCode::Enter);
    open_all(&mut d);
    let mut there = outline(&d);
    there.sort();
    assert_eq!(there, ["Lamp", "Rain"], "{}", d.app.msg);
}

/// The power goes while a project moves to the projects folder, and the disk
/// has another number after the restart, as a USB disk or a second disk can.
/// The note about the move counts only with the old number, so the next start
/// opens an empty project instead of the one that moved.
#[cfg(unix)]
#[test]
fn a_moved_project_is_found_when_its_disk_has_another_number() {
    let dir = std::env::temp_dir().join(format!("wros-moved-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("Writing/The Lamp/manuscript")).unwrap();
    fs::create_dir_all(dir.join("Documents")).unwrap();
    let dir = dir.canonicalize().unwrap();
    let (from, to) = (dir.join("Writing/The Lamp"), dir.join("Documents/The Lamp"));
    let state = dir.join("state.toml");
    crate::books::remember(&state, &from);
    crate::books::prepare_move(&state, &from, &to).unwrap();
    fs::rename(&from, &to).unwrap();
    assert_eq!(crate::books::last(&state), Some(to.clone()));

    let record = dir.join("state.move.json");
    let mut moved: serde_json::Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    let disk = moved["folder"][0].as_u64().unwrap();
    moved["folder"][0] = (disk + 1).into();
    fs::write(&record, moved.to_string()).unwrap();
    assert_eq!(crate::books::last(&state), Some(to));
    let _ = fs::remove_dir_all(&dir);
}

/// They make a scene, write in it, and replace a word in the whole project.
/// Then they make another scene, which reads the project again. Ctrl-Z in the
/// outline takes that scene back, but not the replacement: "1 scene changed
/// since, left as it is", and nobody changed it. The same in an older scene
/// when it begins with an empty line.
#[test]
fn a_replacement_is_undone_in_a_scene_made_today() {
    let scene = |d: &mut Desk, title: &str| {
        pick(d, "Ferry", 0);
        d.key(KeyCode::Char('n'));
        d.typed(title);
        d.key(KeyCode::Enter);
        open_all(d);
    };
    for made in [true, false] {
        let scenes = [("Ferry", "The boat burned."), ("Lamp", "It burned.")];
        let mut d = small("replace-today", &scenes[..2 - usize::from(made)]);
        if made {
            scene(&mut d, "Lamp");
        }
        pick(&mut d, "Lamp", 0);
        d.key(KeyCode::Enter);
        if made {
            d.typed("It burned.");
        } else {
            d.key(KeyCode::Enter);
        }
        d.run(Action::FindInBook);
        d.typed("burned");
        d.key(KeyCode::Tab);
        d.typed("sank");
        d.ctrl('r');
        d.keys(&[KeyCode::Char('y'), KeyCode::Esc, KeyCode::Esc]);
        scene(&mut d, "Storm");
        for _ in 0..2 {
            pick(&mut d, "Ferry", 0);
            d.ctrl('z');
            open_all(&mut d);
        }
        assert!(!outline(&d).contains(&"Storm".to_string()));
        for (title, words) in scenes {
            let node = d.app.project.nodes.iter().find(|n| n.title == title);
            assert_eq!(node.unwrap().body.trim(), words, "{}", d.app.msg);
        }
    }
}

/// A scene goes to the Trash, and then the part it was in. The chapter is
/// brought back out of that part, and that is undone. Now the scene comes back
/// to a chapter outside every part. Without the two steps in between its part
/// is made for it again too.
#[test]
fn a_scene_comes_back_to_its_part_when_its_chapter_was_there_for_a_moment() {
    let back = |undone: bool| {
        let scenes = [("Lamp", "It burned."), ("Ferry", "It left.")];
        let mut d = small("back-undone", &scenes);
        for title in ["Ferry", "Part One"] {
            pick(&mut d, title, 0);
            d.keys(&[KeyCode::Char('d'), KeyCode::Char('y')]);
            open_all(&mut d);
        }
        if undone {
            pick(&mut d, "Rain", 0);
            d.key(KeyCode::Char('u'));
            d.ctrl('z');
            open_all(&mut d);
            assert!(outline(&d).is_empty(), "{:?}", outline(&d));
        }
        pick(&mut d, "Ferry", 0);
        d.key(KeyCode::Char('u'));
        open_all(&mut d);
        outline(&d)
    };
    assert_eq!(back(false), ["Part One", "Rain", "Ferry"]);
    assert_eq!(back(true), ["Part One", "Rain", "Ferry"]);
}
