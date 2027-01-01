//! What the long runs of `player.rs` and `tests/stop-anywhere` found on the
//! desk, each in its fewest steps. Every test here fails until its fault is
//! fixed.

use super::player_faults::{open_all, outline, pick, small};
use super::*;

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
