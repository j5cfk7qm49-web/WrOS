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
