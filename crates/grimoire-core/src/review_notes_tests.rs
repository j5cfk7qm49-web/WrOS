use super::*;
use std::{fs, path::PathBuf};
fn root(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("wros-review-notes-{tag}-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("novel.toml"), "title = 'Original'\n").unwrap();
    root
}
fn add(store: &mut Store<ReviewNotes>, path: &str, text: &str) -> u64 {
    store
        .update(|s| {
            s.add(
                path,
                Anchor::capture(text, 0, text.len())?,
                "Original review λ".into(),
            )
        })
        .unwrap()
}

#[test]
fn r13_rejected_chapter_move_checks_each_scene() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("novel.toml"), "title = 'Untitled'").unwrap();
    let chapter = root.join("chapter");
    fs::create_dir(&chapter).unwrap();
    for scene in ["chapter/a.md", "chapter/b.md"] {
        fs::write(root.join(scene), "Original").unwrap();
        add(&mut ReviewNotes::load(root).unwrap(), scene, "Original");
    }
    AFTER_MOVE_PREPARE.set(Some(|to| {
        let chapter = to.parent().unwrap().join("chapter");
        fs::rename(chapter.join("a.md"), chapter.join("old.md")).unwrap();
        fs::write(chapter.join("a.md"), "Replacement").unwrap();
        fs::create_dir(to).unwrap();
        fs::write(to.join("taken"), "Outside").unwrap();
    }));
    assert!(tracked_rename(&chapter, &root.join("other")).is_err());
    let mut store = ReviewNotes::load(root).unwrap();
    assert_eq!(store.value.register("chapter/b.md").unwrap(), 2);
    assert!(store.value.register("chapter/a.md").is_err());
}

#[test]
fn r5_a_rejected_move_leaves_revision_notes_connected() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("novel.toml"), "title = 'Untitled'\n").unwrap();
    let a = root.join("a.md");
    let b = root.join("b.md");
    fs::write(&a, "First scene").unwrap();
    add(&mut ReviewNotes::load(root).unwrap(), "a.md", "First scene");
    AFTER_MOVE_PREPARE.set(Some(|to| fs::write(to, "Outside words").unwrap()));
    assert!(tracked_rename(&a, &b).is_err());
    assert_eq!(fs::read_to_string(&a).unwrap(), "First scene");
    assert_eq!(fs::read_to_string(&b).unwrap(), "Outside words");
    fs::remove_file(&b).unwrap();
    tracked_rename(&a, &b).unwrap();
    let store = ReviewNotes::load(root).unwrap();
    assert_eq!(store.value.document(1).unwrap().path, "b.md");
    assert!(!store.value.document(1).unwrap().needs_reconnect);
}

#[test]
fn r5_a_rejected_outline_move_can_be_retried() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("novel.toml"), "title = 'Untitled'\n").unwrap();
    let a = root.join("a.md");
    let b = root.join("b.md");
    fs::write(&a, "First scene").unwrap();
    add(&mut ReviewNotes::load(root).unwrap(), "a.md", "First scene");
    AFTER_MOVE_PREPARE.set(Some(|to| fs::write(to, "Outside words").unwrap()));
    let moves = [(a.clone(), b.clone())];
    assert!(crate::project::apply_moves(root, &moves, false).is_err());
    assert_eq!(fs::read_to_string(&a).unwrap(), "First scene");
    assert_eq!(fs::read_to_string(&b).unwrap(), "Outside words");
    fs::remove_file(&b).unwrap();
    crate::project::apply_moves(root, &moves, false).unwrap();
    assert_eq!(fs::read_to_string(&b).unwrap(), "First scene");
}

#[test]
fn r5_a_rejected_trash_move_can_be_retried() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("novel.toml"), "title = 'Untitled'\n").unwrap();
    let scene = root.join("a.md");
    fs::write(&scene, "First scene").unwrap();
    add(&mut ReviewNotes::load(root).unwrap(), "a.md", "First scene");
    AFTER_MOVE_PREPARE.set(Some(|to| fs::write(to, "Outside words").unwrap()));
    assert!(crate::project::trash(root, &scene).is_err());
    let to = crate::project::trash(root, &scene).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), "First scene");
    assert!(!scene.exists());
}

#[test]
fn r7c_keep_both_reports_both_failures() {
    use crate::{project, sync};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("novel.toml"), "title = 'Untitled'\n").unwrap();
    fs::create_dir(root.join("manuscript")).unwrap();
    let scene = root.join("manuscript/Leaf.md");
    fs::write(&scene, "First scene").unwrap();
    let copy = sync::write_conflict_copy(&scene, "---\ntitle: Leaf\n---\nOther words").unwrap();
    add(
        &mut ReviewNotes::load(root).unwrap(),
        copy.strip_prefix(root).unwrap().to_str().unwrap(),
        "Other words",
    );
    FAIL_MOVE_FINISH.set(true);
    fn race(p: &Path) {
        if p.extension().is_some_and(|ext| ext == "md") {
            fs::write(p, "Outside").unwrap();
        } else {
            crate::sync::BEFORE_PUBLISH.set(Some(race));
        }
    }
    sync::BEFORE_PUBLISH.set(Some(race));
    let out = project::settle(root, &copy, project::Settle::KeepBoth, None).unwrap();
    let warning = out.warning.unwrap();
    assert!(warning.contains("title"), "{warning}");
    assert!(warning.contains("revision notes"), "{warning}");
}

#[test]
fn r7c_keep_both_follows_its_own_link() {
    use crate::{project, sync};
    for name in ["Leaf", "01-Leaf"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("manuscript")).unwrap();
        let scene = root.join(format!("manuscript/{name}.md"));
        fs::write(&scene, "First scene").unwrap();
        let copy = sync::write_conflict_copy(&scene, "Other words").unwrap();
        let rel = copy.strip_prefix(root).unwrap().to_string_lossy();
        let text = format!("---\ntitle: Leaf\n---\n[[{rel}]]");
        fs::write(&copy, &text).unwrap();
        let out = project::settle(root, &copy, project::Settle::KeepBoth, None).unwrap();
        let kept = out.kept.unwrap();
        let saved = fs::read_to_string(&kept).unwrap();
        let (_, link) = saved.split_once("[[").unwrap();
        let (target, rest) = link.split_once("]]").unwrap();
        assert!(!rest.contains("[["), "{saved}");
        let file = target.strip_suffix(".md").unwrap_or(target);
        assert_eq!(root.join(format!("{file}.md")), kept, "{saved}");
    }
}

#[test]
fn r5_restoring_from_trash_reports_the_completed_move() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("novel.toml"), "title = 'Untitled'\n").unwrap();
    fs::create_dir(root.join("manuscript")).unwrap();
    let scene = root.join("manuscript/01-Gravel.md");
    fs::write(&scene, "First scene").unwrap();
    add(
        &mut ReviewNotes::load(root).unwrap(),
        "manuscript/01-Gravel.md",
        "First scene",
    );
    let gone = crate::project::trash(root, &scene).unwrap();
    FAIL_MOVE_FINISH.set(true);
    let (back, note) = crate::project::restore_with_note(root, &gone).unwrap();
    assert_eq!(back, scene);
    assert!(note.unwrap().contains("revision notes"));
    assert_eq!(fs::read_to_string(back).unwrap(), "First scene");
}

#[cfg(unix)]
#[test]
fn r5_linked_trash_does_not_receive_or_list_scene_files() {
    use crate::{project, sync};
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = temp.path();
    let trash = outside.path().join("trash");
    fs::create_dir(&trash).unwrap();
    fs::write(trash.join("1234567890-paper.md"), "Someone else's words.").unwrap();
    std::os::unix::fs::symlink(outside.path(), root.join(".grimoire")).unwrap();
    fs::create_dir(root.join("manuscript")).unwrap();
    let scene = root.join("manuscript/01-Gravel.md");
    fs::write(&scene, "First scene").unwrap();
    let p = project::Project::load(root).unwrap();
    assert!(!p.nodes.iter().any(|n| n.area == project::Area::Trash));
    assert!(project::trash(root, &scene).is_err());
    assert!(sync::park_in_trash(root, &scene, "Words to keep").is_err());
    assert_eq!(fs::read_to_string(scene).unwrap(), "First scene");
    assert_eq!(fs::read_dir(trash).unwrap().count(), 1);
}

#[test]
fn r5_a_completed_conflict_trash_move_can_be_undone() {
    use crate::{project, sync};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("novel.toml"), "title = 'Untitled'\n").unwrap();
    fs::create_dir(root.join("manuscript")).unwrap();
    let scene = root.join("manuscript/01-Gravel.md");
    fs::write(&scene, "First scene").unwrap();
    let copy = sync::write_conflict_copy(&scene, "Other words").unwrap();
    let rel = copy
        .strip_prefix(root)
        .unwrap()
        .to_str()
        .unwrap()
        .replace('\\', "/");
    add(&mut ReviewNotes::load(root).unwrap(), &rel, "Other words");
    FAIL_MOVE_FINISH.set(true);
    let result = project::settle(
        root,
        &copy,
        project::Settle::TakeCopy,
        Some(sync::Fingerprint::of("First scene")),
    )
    .unwrap();
    assert_eq!(result.moves.len(), 1, "{:?}", result.warning);
    let (from, to) = &result.moves[0];
    assert_eq!(from, &copy);
    assert_eq!(fs::read_to_string(to).unwrap(), "Other words");
    assert!(result.warning.unwrap().contains("Trash"));
    project::apply_moves(root, &[(to.clone(), from.clone())], false).unwrap();
    assert_eq!(fs::read_to_string(copy).unwrap(), "Other words");
}

#[test]
fn r5_a_completed_rename_still_updates_links_when_note_storage_fails() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("novel.toml"), "title = 'Untitled'\n").unwrap();
    fs::create_dir(root.join("manuscript")).unwrap();
    let scene = root.join("manuscript/01-Gravel.md");
    let other = root.join("manuscript/02-Water.md");
    fs::write(&scene, "First scene").unwrap();
    fs::write(&other, "See [[01-Gravel]].").unwrap();
    add(
        &mut ReviewNotes::load(root).unwrap(),
        "manuscript/01-Gravel.md",
        "First scene",
    );
    FAIL_MOVE_FINISH.set(true);
    let renamed = crate::project::rename_with_dictionary(&scene, "Sand", &|_| false).unwrap();
    assert!(renamed.to.exists());
    assert!(!scene.exists());
    assert_eq!(fs::read_to_string(other).unwrap(), "See [[01-Sand]].");
    assert!(
        ReviewNotes::load(root)
            .unwrap()
            .value
            .document(1)
            .unwrap()
            .needs_reconnect
    );
}
#[test]
fn exact_unicode_context_movement_and_ambiguity_use_original_byte_ranges() {
    let text = "İ café 🦊 e\u{301} — the silver key rests here.";
    let start = text.find("the silver").unwrap();
    let anchor = Anchor::capture(text, start, start + 14).unwrap();
    assert_eq!(
        &text[anchor.locate(text).unwrap().0..anchor.locate(text).unwrap().1],
        "the silver key"
    );
    let moved = format!("A new paragraph.\n{text}");
    assert_eq!(
        anchor.locate(&moved).unwrap().0,
        start + "A new paragraph.\n".len()
    );
    assert!(anchor.locate(&format!("{text}\n{text}")).is_none());
    assert!(anchor.locate(&text.replace("silver", "golden")).is_none());
    assert!(Anchor::capture(text, 1, 5).is_err());
    assert!(Anchor::capture("a".repeat(300).as_str(), 100, 101).is_err());
}
#[test]
fn document_ids_survive_folder_rename_swap_trash_restore_and_restart() {
    let root = root("moves");
    fs::create_dir_all(root.join("manuscript/chapter")).unwrap();
    let a = root.join("manuscript/chapter/01-A.md");
    let b = root.join("manuscript/chapter/02-B.md");
    let original = "---\ntitle: 'Author title'\ncustom: λ\n---\n\nOriginal 🦊.\n";
    fs::write(&a, original).unwrap();
    fs::write(&b, "Different source").unwrap();
    let mut store = ReviewNotes::load(&root).unwrap();
    add(&mut store, "manuscript/chapter/01-A.md", "Original 🦊.");
    add(&mut store, "manuscript/chapter/02-B.md", "Different source");
    crate::project::apply_moves(
        &root,
        &[(a.clone(), b.clone()), (b.clone(), a.clone())],
        false,
    )
    .unwrap();
    assert_eq!(fs::read_to_string(&b).unwrap(), original);
    let value = ReviewNotes::load(&root).unwrap().value;
    assert_eq!(value.notes[0].current.document_id, 1);
    assert_eq!(
        value.document(1).unwrap().path,
        "manuscript/chapter/02-B.md"
    );
    assert_eq!(
        value.document(2).unwrap().path,
        "manuscript/chapter/01-A.md"
    );
    let folder = crate::project::rename(&root.join("manuscript/chapter"), "Renamed").unwrap();
    let scene = folder.join("02-B.md");
    let trashed = crate::project::trash(&root, &scene).unwrap();
    let restored = crate::project::restore(&root, &trashed).unwrap();
    let value = ReviewNotes::load(&root).unwrap().value;
    assert_eq!(root.join(&value.document(1).unwrap().path), restored);
    assert!(!value.document(1).unwrap().needs_reconnect);
    assert_eq!(fs::read_to_string(restored).unwrap(), original);
    assert_eq!(value.document(1).unwrap().previous_paths.len(), 4);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn prepared_or_failed_moves_are_durably_unavailable_not_rebound_by_path() {
    let root = root("interruption");
    let a = root.join("a.md");
    let b = root.join("b.md");
    fs::write(&a, "Original").unwrap();
    let mut store = ReviewNotes::load(&root).unwrap();
    add(&mut store, "a.md", "Original");
    let guard = MoveGuard::prepare(&[(a.clone(), b.clone())]).unwrap();
    drop(guard); // process death before filesystem move
    let mut recovered = ReviewNotes::load(&root).unwrap();
    assert!(recovered.value.document(1).unwrap().needs_reconnect);
    assert!(recovered.update(|s| s.register("a.md")).is_err());
    assert!(crate::project::rename(&a, "b").is_err());
    assert_eq!(fs::read_to_string(&a).unwrap(), "Original");
    recovered.update(|s| s.relocate(1, "a.md")).unwrap(); // explicit author reconnection
    let guard = MoveGuard::prepare(&[(a.clone(), b.clone())]).unwrap();
    fs::rename(a, b).unwrap();
    drop(guard); // process death after move but before identity commit
    let mut recovered = ReviewNotes::load(&root).unwrap();
    assert!(recovered.value.document(1).unwrap().needs_reconnect);
    recovered.update(|s| s.relocate(1, "b.md")).unwrap();
    assert_eq!(recovered.value.notes[0].current.document_id, 1);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn metadata_conflicts_schema_bounds_aliases_and_prototype_data_preserve_originals() {
    let root = root("preservation");
    let mut store = ReviewNotes::load(&root).unwrap();
    let id = add(&mut store, "a.md", "Original");
    let old = store.value.clone();
    assert!(
        store
            .update(|s| s.revise(id, |v| v.comment = String::new()))
            .is_err()
    );
    assert_eq!(store.value, old);
    let path = root.join(PATH);
    for bytes in [
        b"corrupt".to_vec(),
        b"{\"schema_version\":99}".to_vec(),
        vec![b' '; crate::statefile::MAX_BYTES + 1],
    ] {
        fs::write(&path, &bytes).unwrap();
        assert!(ReviewNotes::load(&root).is_err());
        assert!(store.update(|_| Ok(())).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::remove_file(&path).unwrap();
    #[cfg(unix)]
    {
        let original = root.join("original");
        fs::write(&original, "preserve").unwrap();
        std::os::unix::fs::symlink(&original, &path).unwrap();
        assert!(ReviewNotes::load(&root).is_err());
        assert_eq!(fs::read_to_string(original).unwrap(), "preserve");
        fs::remove_file(&path).unwrap();
    }
    fs::write(
        root.join(".grimoire/writingdeck/annotations.json"),
        "prototype",
    )
    .unwrap();
    assert!(ReviewNotes::load(&root).is_err());
    assert!(!path.exists());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn comment_and_anchor_versions_are_preserved_and_limits_refuse_discard() {
    let root = root("versions");
    let mut store = ReviewNotes::load(&root).unwrap();
    let id = add(&mut store, "a.md", "Original");
    let original = store.value.notes[0].current.clone();
    for n in 0..64 {
        store
            .update(|s| s.revise(id, |v| v.comment = format!("Revision {n}")))
            .unwrap();
    }
    let bytes = fs::read(root.join(PATH)).unwrap();
    assert_eq!(store.value.notes[0].previous[0], original);
    assert!(
        store
            .update(|s| s.revise(id, |v| v.comment = "one too many".into()))
            .is_err()
    );
    assert_eq!(fs::read(root.join(PATH)).unwrap(), bytes);
    assert!(
        store
            .update(|s| {
                s.documents.push(s.documents[0].clone());
                Ok(())
            })
            .is_err()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn document_locators_cannot_alias_an_existing_identity() {
    let mut notes = ReviewNotes::default();
    assert_eq!(notes.register("chapter/scene.md").unwrap(), 1);
    for path in [
        "chapter//scene.md",
        "chapter/./scene.md",
        "chapter/../scene.md",
        "./chapter/scene.md",
    ] {
        assert!(notes.register(path).is_err(), "{path}");
    }
    assert_eq!(notes.documents.len(), 1);
}
