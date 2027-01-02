//! Projects that RC36's own app wrote, opened and moved to the new format
//! here. They are in `tests/fixtures/from-rc36`.

use super::*;

/// A copy of one of them, in a folder of its own.
fn made_by_rc36(name: &str) -> (tempfile::TempDir, PathBuf) {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let from = entry.unwrap().path();
            let to = to.join(from.file_name().unwrap());
            if from.is_dir() {
                copy(&from, &to);
            } else {
                fs::copy(&from, &to).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("The Lamp");
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/from-rc36");
    copy(&from.join(name), &root);
    (dir, root)
}

/// The scene is a list from another program, with `•` in front of each line,
/// and the writer kept it as a milestone. RC36 counted the dots as words.
#[test]
fn a_milestone_from_rc36_with_a_list_in_it_opens() {
    let (_dir, root) = made_by_rc36("a-list-and-a-milestone");
    let mut d = Desk::open(root, 120, 40);
    d.app.run_action(palette::Action::Milestones);
    d.draw();
    assert!(d.shows("First draft"), "{}", d.screen());
    d.key(KeyCode::Esc);
    d.app.run_action(palette::Action::ReviewNotes);
    d.draw();
    assert!(d.shows("Who is Wren?"), "{}", d.screen());
    d.key(KeyCode::Esc);
    // And its scene can have another name.
    let scene = |d: &Desk| d.app.project.nodes.iter().any(|n| n.title == "Errands");
    d.app.focus = Focus::Tree;
    let nodes = &d.app.project.nodes;
    d.app.sel = (d.app.visible.iter())
        .position(|&i| nodes[i].title == "The list")
        .unwrap();
    d.key(KeyCode::Char('r'));
    d.typed("Errands");
    d.key(KeyCode::Enter);
    assert!(scene(&d), "{}", d.app.msg);
}
