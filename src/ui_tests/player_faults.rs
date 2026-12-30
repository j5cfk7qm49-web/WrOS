//! What the writer of `player.rs` found on the desk, each in its fewest steps.
//! Every test here fails until its fault is fixed.

use super::*;
use crate::palette::Action;

/// The rows of the manuscript, as the outline shows them.
fn outline(d: &Desk) -> Vec<String> {
    let nodes = &d.app.project.nodes;
    let row =
        |&i: &usize| (nodes[i].in_manuscript && nodes[i].depth > 0).then(|| nodes[i].title.clone());
    d.app.visible.iter().filter_map(row).collect()
}

/// Select a row of the outline, the `n`th with that title.
fn pick(d: &mut Desk, title: &str, n: usize) {
    d.app.focus = Focus::Tree;
    let nodes = &d.app.project.nodes;
    let rows = d.app.visible.iter().enumerate();
    let mut rows = rows.filter(|(_, i)| nodes[**i].title == title);
    d.app.sel = rows.nth(n).unwrap().0;
    d.draw();
}

/// A project with one part, one chapter and those scenes.
fn small(tag: &str, scenes: &[(&str, &str)]) -> Desk {
    let root = book(tag, true);
    let part = root.join("manuscript");
    fs::remove_dir_all(&part).unwrap();
    let chapter = part.join("01-Part-One/01-Rain");
    fs::create_dir_all(&chapter).unwrap();
    for (i, (title, words)) in scenes.iter().enumerate() {
        let file = format!("0{}-{title}.md", i + 1);
        let words = format!("---\ntitle: \"{title}\"\n---\n\n{words}\n");
        fs::write(chapter.join(file), words).unwrap();
    }
    Desk::open(root, 100, 40)
}

/// The words of the open scene, and what the page shows of it.
fn shown(d: &Desk) -> String {
    let e = &d.app.editor;
    let line = |y| e.face(y).letters().into_iter().collect::<String>();
    (0..e.lines.len()).map(line).collect::<Vec<_>>().join("\n")
}

/// A scene goes to the Trash. Then its chapter moves, or gets another name.
/// Brought back, the scene isn't in its chapter: a new one is made for it, with
/// the old name and the old place.
#[test]
fn a_scene_comes_back_to_its_chapter_wherever_that_is() {
    let mut d = small(
        "back-home",
        &[("Lamp", "It burned."), ("Ferry", "It left.")],
    );
    pick(&mut d, "Ferry", 0);
    d.keys(&[KeyCode::Char('d'), KeyCode::Char('y')]);
    pick(&mut d, "Rain", 0);
    d.key(KeyCode::Char('r'));
    d.typed("Storm");
    d.key(KeyCode::Enter);
    let nodes = &mut d.app.project.nodes;
    nodes.iter_mut().for_each(|n| n.expanded = true);
    d.app.refresh_visible();
    pick(&mut d, "Ferry", 0);
    d.key(KeyCode::Char('u'));
    assert_eq!(outline(&d), ["Part One", "Storm", "Lamp", "Ferry"]);
}
