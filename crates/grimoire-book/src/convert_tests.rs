use super::*;
use crate::working::tests::{files, project};

static TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());
static DATA: std::sync::Mutex<Option<tempfile::TempDir>> = std::sync::Mutex::new(None);

pub(super) fn data_dir() -> PathBuf {
    DATA.lock().unwrap().as_ref().unwrap().path().to_path_buf()
}

struct Data {
    _held: std::sync::MutexGuard<'static, ()>,
}

impl Drop for Data {
    fn drop(&mut self) {
        DATA.lock().unwrap().take();
    }
}

fn own_data() -> Data {
    let held = TEST.lock().unwrap_or_else(|e| e.into_inner());
    *DATA.lock().unwrap() = Some(tempfile::tempdir().unwrap());
    Data { _held: held }
}

fn go(old: &Path) -> Result<PathBuf> {
    convert(old, &AtomicBool::new(false), &mut |_| {})
}

/// A line of the list this computer keeps.
fn moved(old: &Path, new: &Path, project: &str, trying: bool) -> Moved {
    let line = serde_json::json!({
        "old": old,
        "source": source_directory(old),
        "new": new,
        "hidden": hidden_for(new),
        "project": project,
        "trying": trying,
    });
    serde_json::from_value(line).unwrap()
}

fn beside(old: &Path) -> Vec<String> {
    let dir = fs::read_dir(old.parent().unwrap()).unwrap().flatten();
    let mut all: Vec<_> = dir
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    all
}

#[test]
fn the_new_project_has_everything_and_the_old_one_only_a_note() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    fs::write(old.join(".grimoire/project-id"), "0123456789abcdef").unwrap();
    fs::write(old.join("cover.png"), b"\x89PNG not text \xff").unwrap();
    fs::create_dir_all(old.join(".grimoire/history/x")).unwrap();
    fs::write(old.join(".grimoire/history/x/1.md"), "Before.").unwrap();
    let mut before = files(&old);
    let new = go(&old).unwrap();
    assert_eq!(beside(&old), ["The Lamp", "The Lamp (new)"]);
    let mut after = files(&old);
    assert!(after.remove(NOTE).is_some());
    assert_eq!(after, before);
    // Its own identity: it never syncs into the old one's folder.
    before.remove(".grimoire/project-id");
    let there = files(&new);
    for (at, bytes) in &before {
        assert_eq!(there.get(at), Some(bytes), "{at}");
    }
    assert!(!there.contains_key(".grimoire/project-id"));
    assert!(!is_old(&new) && is_old(&old));
    Store::open(&new).unwrap();
}

#[test]
fn a_project_is_moved_once() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let new = go(&old).unwrap();
    assert_eq!(moved_to(&old), Some(new.clone()));
    let e = go(&old).unwrap_err().to_string();
    assert!(e.contains("moved already"), "{e}");
    // Without the note, this computer still knows.
    fs::remove_file(old.join(NOTE)).unwrap();
    assert_eq!(moved_to(&old), Some(new.clone()));
    assert!(!can_move(&old), "it would only be refused");
    assert!(go(&new).unwrap_err().to_string().contains("already"));
    assert_eq!(beside(&old).len(), 2);
}

/// A network drive can have no lock for a folder that's only read.
#[test]
#[cfg(target_os = "linux")]
fn a_folder_without_a_lock_isnt_said_to_be_moving() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    NO_FOLDER_LOCK.set(true);
    let new = go(&old);
    NO_FOLDER_LOCK.set(false);
    assert!(new.unwrap().is_dir());
}

#[test]
fn stopping_at_any_step_leaves_nothing() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let before = files(&old);
    for at in [Step::Copying { files: 2 }, Step::Building, Step::Checking] {
        let stop = AtomicBool::new(false);
        let done = convert(&old, &stop, &mut |s| {
            if s == at {
                stop.store(true, Ordering::Relaxed);
            }
        });
        assert!(done.is_err(), "{at:?}");
        assert_eq!(beside(&old), ["The Lamp"], "{at:?}");
        assert_eq!(files(&old), before);
        assert_eq!(moved_to(&old), None);
    }
    go(&old).unwrap();
}

#[test]
fn a_try_that_was_cut_off_is_cleared_by_the_next() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let new = place_for(&old).unwrap();
    let mut pending = moved(&old, &new, "", true);
    pending.token = Some("this attempt".into());
    remember(&pending).unwrap();
    let left = hidden_for(&new);
    fs::create_dir_all(left.join("manuscript")).unwrap();
    File::create_new(left.join(format!("{MARKER}-this attempt"))).unwrap();
    go(&old).unwrap();
    assert_eq!(beside(&old).len(), 2, "{:?}", beside(&old));
}

#[test]
fn a_hidden_folder_that_wros_didnt_make_stays() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let theirs = hidden_for(&place_for(&old).unwrap());
    fs::create_dir(&theirs).unwrap();
    fs::write(theirs.join("letters.txt"), "My own words.").unwrap();
    let there = || fs::read_to_string(theirs.join("letters.txt")).unwrap_or_default();
    // Stopped, and then all the way.
    let stop = AtomicBool::new(false);
    let done = convert(&old, &stop, &mut |s| {
        if s == Step::Building {
            stop.store(true, Ordering::Relaxed);
        }
    });
    assert!(done.is_err());
    assert_eq!(there(), "My own words.");
    go(&old).unwrap();
    assert_eq!(there(), "My own words.");
    assert_eq!(
        beside(&old),
        [".The Lamp (new).moving", "The Lamp", "The Lamp (new)"]
    );
}

#[test]
fn a_move_that_failed_never_leads_to_another_project() {
    let _data = own_data();
    let (dir, away) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (old, other) = (project(dir.path()), project(away.path()));
    drop(Store::create(&other).unwrap());
    let new = place_for(&old).unwrap();
    // Another project gets the name while this one is still made.
    let done = convert(&old, &AtomicBool::new(false), &mut |s| {
        if s == Step::Checking {
            fs::rename(&other, &new).unwrap();
        }
    });
    assert!(done.is_err());
    assert_eq!(moved_to(&old), None);
    // The power can go before that is known, too.
    remember(&moved(&old, &new, "this one", true)).unwrap();
    assert_eq!(moved_to(&old), None);
    let again = go(&old).unwrap();
    assert_ne!(again, new);
    assert_eq!(moved_to(&old), Some(again));
}

#[test]
fn a_move_under_way_stays_in_the_list_while_another_is_made() {
    let _data = own_data();
    let (dir, two) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (old, other) = (project(dir.path()), project(two.path()));
    let new = place_for(&old).unwrap();
    let made = dir.path().join("made");
    fs::create_dir_all(made.join("manuscript")).unwrap();
    let id = Store::create(&made).unwrap().book.project();
    remember(&moved(&old, &new, &id, true)).unwrap();
    go(&other).unwrap();
    // The new folder appears, and the power goes before anything else.
    fs::rename(&made, &new).unwrap();
    assert_eq!(moved_to(&old), Some(new));
}

#[test]
fn what_isnt_settled_is_named() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let named = |old: &Path| -> Vec<String> {
        let p = Project::load(old).unwrap();
        let all = unsettled(&p).unwrap();
        all.into_iter().map(|u| u.what.replace('\\', "/")).collect()
    };
    assert!(named(&old).is_empty());
    let harbour = old.join("manuscript/01-Part/01-Harbour");
    fs::write(
        harbour.join("01-Wren (from Drive, 2026-12-24 1010).md"),
        "Theirs.",
    )
    .unwrap();
    fs::write(old.join("notes/Old.md"), b"caf\xe9").unwrap();
    // WrOS keeps its plain copies under this name.
    fs::create_dir(old.join("typst")).unwrap();
    fs::write(old.join("typst/paper.typ"), "My own.").unwrap();
    fs::create_dir_all(old.join(".grimoire/recovery/manuscript/01-Part/01-Harbour")).unwrap();
    fs::write(
        old.join(".grimoire/recovery/manuscript/01-Part/01-Harbour/01-Wren.md"),
        "Not saved yet.",
    )
    .unwrap();
    fs::write(harbour.join(".grimoire-moving-0-1-02-Tide.md"), "Moving.").unwrap();
    let all = named(&old);
    for what in [
        "01-Wren.md",
        "from Drive",
        "notes/Old.md",
        ".grimoire-moving-0",
        "typst",
    ] {
        assert!(all.iter().any(|a| a.contains(what)), "{what}: {all:?}");
    }
}

#[test]
fn the_power_going_as_the_new_folder_appears_doesnt_make_a_second() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let new = place_for(&old).unwrap();
    // Before it appeared: nothing happened, and it can be tried again.
    remember(&moved(&old, &new, "", true)).unwrap();
    assert_eq!(moved_to(&old), None);
    assert_eq!(go(&old).unwrap(), new);
    // After it appeared, with no note and no last word in the list.
    fs::remove_file(old.join(NOTE)).unwrap();
    let id = Store::open(&new).unwrap().book.project();
    remember(&moved(&old, &new, &id, true)).unwrap();
    assert_eq!(moved_to(&old), Some(new));
    assert!(go(&old).is_err());
}

/// In two windows, or two at once in one.
#[test]
fn projects_moved_at_the_same_moment_are_all_in_the_list() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let start = std::sync::Barrier::new(8);
    std::thread::scope(|s| {
        for n in 0..8 {
            let (dir, start) = (dir.path(), &start);
            s.spawn(move || {
                for i in 0..10 {
                    start.wait();
                    let old = dir.join(format!("old {n} {i}"));
                    let new = dir.join(format!("new {n} {i}"));
                    remember(&moved(&old, &new, "", false)).unwrap();
                }
            });
        }
    });
    let all = list().unwrap().1;
    let here = all.iter().filter(|m| m.new.starts_with(dir.path()));
    assert_eq!(here.count(), 80);
}

#[test]
fn r2_two_windows_converting_one_project() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let mut other = None;
    let first = convert(&old, &AtomicBool::new(false), &mut |step| {
        if step == Step::Building {
            other = Some(go(&old));
        }
    });
    assert!(first.is_ok() && other.unwrap().is_err());
}

thread_local! {
    pub(super) static AFTER_PUBLISH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[test]
fn the_sync_guard_survives_an_interruption_after_publication() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    AFTER_PUBLISH.with(|flag| flag.set(true));
    assert!(std::panic::catch_unwind(|| go(&old)).is_err());
    assert!(moved_to(&old).unwrap().is_dir());
    // This is the path used by both the app and the installed sync helper.
    assert!(old.join(NOTE).is_file());
    assert!(has_moved(&old));
}

#[test]
fn a_move_cannot_publish_without_a_sync_guard() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let result = convert(&old, &AtomicBool::new(false), &mut |step| {
        if step == Step::Checking {
            fs::create_dir(old.join(NOTE)).unwrap();
        }
    });
    assert!(result.is_err());
    assert!(moved_to(&old).is_none());
    assert_eq!(beside(&old), ["The Lamp"]);
}

#[test]
fn r2_the_conversion_register_goes_with_its_test() {
    let register = {
        let _data = own_data();
        let dir = tempfile::tempdir().unwrap();
        let old = project(dir.path());
        go(&old).unwrap();
        list().unwrap().0
    };
    assert!(!register.exists());
}

#[test]
fn r3_a_pending_name_is_not_ownership() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let new = place_for(&old).unwrap();
    remember(&moved(&old, &new, "", true)).unwrap();
    let left = hidden_for(&new);
    fs::create_dir(&left).unwrap();
    let draft = left.join("draft.md");
    fs::write(&draft, "Keep me").unwrap();
    go(&old).unwrap();
    assert_eq!(fs::read_to_string(draft).unwrap(), "Keep me");
}

fn identify(old: &Path, last: char) {
    let id = format!("00000000-0000-4000-8000-00000000000{last}");
    fs::write(
        old.join(".grimoire/sync.json"),
        serde_json::json!({"project_id": id}).to_string(),
    )
    .unwrap();
    assert!(projects_shelf::project_id_of(old).is_some());
}

#[test]
fn r3_another_project_at_the_same_place() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    identify(&old, '1');
    go(&old).unwrap();
    fs::rename(&old, dir.path().join("First")).unwrap();
    let other = project(dir.path());
    identify(&other, '2');
    assert_eq!(moved_to(&other), None);
    go(&other).unwrap();
}

#[test]
fn r3_a_renamed_source_finishes_its_interrupted_move() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    identify(&old, '1');
    let new = place_for(&old).unwrap();
    let mut pending = moved(&old, &new, "", true);
    pending.id = projects_shelf::project_id_of(&old);
    let hidden = pending.hidden.clone().unwrap();
    book_copy::copy_book_without_sync_identity(&old, &hidden, &AtomicBool::new(false), &mut |_| {})
        .unwrap();
    pending.project = Some(Store::create(&hidden).unwrap().book.project());
    remember(&pending).unwrap();
    let renamed = dir.path().join("Renamed");
    fs::rename(old, &renamed).unwrap();
    go(&renamed).unwrap();
    assert!(!hidden.exists());
    assert_eq!(list().unwrap().1.len(), 1);
}

#[test]
fn r4_unsynced_replacement_has_its_own_move() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    identify(&old, '1');
    go(&old).unwrap();
    fs::rename(&old, dir.path().join("First")).unwrap();
    let other = project(dir.path());
    assert_eq!(moved_to(&other), None);
    go(&other).unwrap();
}

#[test]
fn r4_changed_attachment_stops_conversion() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let cover = old.join("cover.png");
    fs::write(&cover, b"first").unwrap();
    let result = convert(&old, &AtomicBool::new(false), &mut |step| {
        if step == Step::Building {
            fs::write(&cover, b"later").unwrap();
        }
    });
    assert!(result.is_err());
    assert_eq!(beside(&old), ["The Lamp"]);
}

#[cfg(target_os = "linux")]
#[test]
fn r4_a_scene_save_waits_while_the_project_moves() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let mut p = Project::load(&old).unwrap();
    let i = p
        .nodes
        .iter()
        .position(|n| n.path.ends_with("01-Wren.md"))
        .unwrap();
    p.nodes[i].body = "Still writing.".into();
    p.nodes[i].dirty = true;
    convert(&old, &AtomicBool::new(false), &mut |step| {
        if step == Step::Checking {
            assert_eq!(p.save_dirty().waiting, [i]);
        }
    })
    .unwrap();
    assert_eq!(p.save_dirty().saved, [i]);
}

#[test]
fn r4_retry_clears_a_copy_interrupted_before_building() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    assert!(
        std::panic::catch_unwind(|| {
            AFTER_COPY.with(|flag| flag.set(true));
            go(&old).unwrap();
        })
        .is_err()
    );
    go(&old).unwrap();
    assert_eq!(beside(&old), ["The Lamp", "The Lamp (new)"]);
}

thread_local! {
    pub(super) static AFTER_COPY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static AFTER_COMPARE: std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

#[test]
fn r6_conversion_leaves_recovery_that_arrives_during_the_checks() {
    const KEPT: &str = ".grimoire/recovery/manuscript/01-Part/01-Harbour/01-Wren.md";
    fn keep(old: &Path) {
        let at = old.join(KEPT);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(at, "Recovered lantern words.").unwrap();
    }

    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    for late in [false, true] {
        let room = dir.path().join(if late { "after" } else { "before" });
        fs::create_dir(&room).unwrap();
        let old = project(&room);
        let new = place_for(&old).unwrap();
        let result = convert(&old, &AtomicBool::new(false), &mut |step| {
            if step == Step::Checking {
                if late {
                    AFTER_COMPARE.with(|hook| hook.set(Some(keep)));
                } else {
                    keep(&old);
                }
            }
        });
        assert_eq!(
            fs::read_to_string(old.join(KEPT)).unwrap(),
            "Recovered lantern words."
        );
        assert!(
            result.is_err(),
            "published with unsettled words: {result:?}"
        );
        assert!(!new.exists());
        assert!(!has_moved(&old));
        fs::remove_file(old.join(KEPT)).unwrap();
        assert_eq!(go(&old).unwrap(), new);
    }
}

/// Stops a conversion once the words are copied. Returns the unfinished copy.
#[cfg(target_os = "linux")]
fn interrupted(old: &Path) -> PathBuf {
    let interrupted = std::panic::catch_unwind(|| {
        AFTER_COPY.set(true);
        go(old)
    })
    .expect_err("the conversion did not reach the interruption");
    assert_eq!(
        interrupted.downcast_ref::<&str>(),
        Some(&"interrupted after copying")
    );
    let pending = list()
        .unwrap()
        .1
        .into_iter()
        .rev()
        .find(|m| m.trying && m.old == old)
        .unwrap();
    pending.hidden.unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn r6_retry_clears_only_its_own_interrupted_copy_after_rename() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    for synced in [false, true] {
        let room = dir.path().join(if synced { "synced" } else { "unsynced" });
        fs::create_dir(&room).unwrap();
        let old = project(&room);
        if synced {
            identify(&old, '1');
        }
        let first = interrupted(&old);
        let renamed = room.join("Renamed");
        fs::rename(&old, &renamed).unwrap();
        let replacement = project(&room);
        if synced {
            identify(&replacement, '2');
        }
        let second = interrupted(&replacement);
        assert_ne!(first, second);
        assert!(first.exists());
        go(&renamed).unwrap();
        assert!(
            !first.exists(),
            "the same project left its interrupted copy behind"
        );
        assert!(second.exists());
        let pending: Vec<_> = list().unwrap().1.into_iter().filter(|m| m.trying).collect();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].hidden.as_ref(), Some(&second));
        go(&replacement).unwrap();
        assert!(!second.exists());
    }
}

/// The list of this computer can be lost, with the note still in the project.
#[cfg(target_os = "linux")]
#[test]
fn a_cut_off_move_goes_on_without_the_list() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let copy = interrupted(&old);
    let (path, all) = list().unwrap();
    leave_pending_note(&all[0]).unwrap();
    fs::remove_file(path).unwrap();
    assert!(copy.exists() && can_move(&old));
    let new = go(&old).unwrap();
    assert!(!copy.exists(), "{}", copy.display());
    assert_eq!(moved_to(&old), Some(new));
    assert_eq!(beside(&old).len(), 2, "{:?}", beside(&old));
}

/// A folder copied by hand has the same ID. Both can be moved while both are there.
#[cfg(target_os = "linux")]
#[test]
fn a_copied_project_with_the_same_id_has_its_own_move() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    identify(&old, '1');
    let twin = project(&dir.path().join("Copies"));
    identify(&twin, '1');
    let first = go(&old).unwrap();
    assert_eq!(moved_to(&twin), None);
    assert!(can_move(&twin));
    let second = go(&twin).unwrap();
    assert_ne!(first, second);
    // Without the notes, this computer still knows which is which.
    for (from, to) in [(&old, &first), (&twin, &second)] {
        fs::remove_file(from.join(NOTE)).unwrap();
        assert_eq!(moved_to(from).as_ref(), Some(to));
    }
    // One that was brought back from a backup is the same project.
    let away = dir.path().join("Away");
    fs::rename(&old, &away).unwrap();
    fs::rename(&twin, dir.path().join("Twin")).unwrap();
    let back = project(dir.path());
    identify(&back, '1');
    assert!(moved_to(&back).is_some());
}

/// A disk can have another number after a restart. The folders keep theirs.
#[cfg(target_os = "linux")]
#[test]
fn an_interrupted_copy_goes_when_the_disk_has_another_number() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    assert!(projects_shelf::project_id_of(&old).is_none());
    let copy = interrupted(&old);
    let (path, mut all) = list().unwrap();
    let moving = &mut all[0];
    moving.source.as_mut().unwrap().device += 1;
    moving.staging.as_mut().unwrap().device += 1;
    atomic::write(&path, &serde_json::to_vec_pretty(&all).unwrap()).unwrap();
    assert!(copy.exists());
    let new = go(&old).unwrap();
    assert!(!copy.exists(), "{}", copy.display());
    assert!(list().unwrap().1.iter().all(|m| !m.trying));

    let (path, mut all) = list().unwrap();
    all[0].source.as_mut().unwrap().device += 1;
    atomic::write(&path, &serde_json::to_vec_pretty(&all).unwrap()).unwrap();
    fs::remove_file(old.join(NOTE)).unwrap();
    assert_eq!(moved_to(&old), Some(new));
}

#[test]
fn r5_conversion_refuses_to_go_past_unsettled_recovery() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let at = old.join(".grimoire/recovery/manuscript/01-Part/01-Harbour/01-Wren.md");
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(&at, "Not saved yet.").unwrap();
    assert!(!unsettled(&Project::load(&old).unwrap()).unwrap().is_empty());
    assert!(go(&old).is_err());
    assert!(!has_moved(&old));
    assert!(!place_for(&old).unwrap().exists());
    assert_eq!(fs::read_to_string(&at).unwrap(), "Not saved yet.");
}

#[test]
fn r5_an_unsynced_conversion_does_not_claim_a_replacement_at_its_old_path() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    assert!(projects_shelf::project_id_of(&old).is_none());
    let first = go(&old).unwrap();
    fs::remove_file(old.join(NOTE)).unwrap();
    assert_eq!(moved_to(&old), Some(first.clone()));
    let renamed = dir.path().join("Renamed");
    fs::rename(old, &renamed).unwrap();
    let next = project(dir.path());
    assert_eq!(moved_to(&next), None);
    assert_ne!(go(&next).unwrap(), first);
    assert_eq!(moved_to(&renamed), Some(first));
}

#[cfg(target_os = "linux")]
#[test]
fn r5_a_failed_cleanup_keeps_the_record_and_blocks_retry() {
    use std::os::unix::fs::PermissionsExt as _;

    let probe = tempfile::tempdir().unwrap();
    fs::set_permissions(probe.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let can_write = File::create(probe.path().join("probe")).is_ok();
    fs::set_permissions(probe.path(), fs::Permissions::from_mode(0o700)).unwrap();
    if can_write {
        return;
    }
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    let stop = AtomicBool::new(false);
    let mut staging = None;
    let result = convert(&old, &stop, &mut |step| {
        if step == Step::Building {
            let pending = list().unwrap().1.remove(0);
            let tmp = pending.hidden.unwrap();
            let token = pending.token.unwrap();
            fs::remove_file(tmp.join(format!("{MARKER}-{token}"))).unwrap();
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o500)).unwrap();
            staging = Some(tmp);
            stop.store(true, Ordering::Relaxed);
        }
    });
    assert!(result.is_err());
    let staging = staging.unwrap();
    let pending = list().unwrap().1;
    let blocked = go(&old);

    fs::set_permissions(&staging, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].hidden.as_ref(), Some(&staging));
    assert!(blocked.is_err());
    go(&old).unwrap();
    assert!(!staging.exists());
}

#[test]
fn r5_a_missing_book_file_is_not_a_legacy_conversion() {
    let _data = own_data();
    let dir = tempfile::tempdir().unwrap();
    let old = project(dir.path());
    drop(Store::create(&old).unwrap());
    fs::remove_dir_all(old.join(crate::store::DIR)).unwrap();
    fs::remove_dir_all(old.join(COPIES)).unwrap();
    fs::create_dir(old.join(COPIES)).unwrap();
    fs::write(old.join(COPIES).join("wros.typ"), crate::store::HELPERS).unwrap();
    assert!(had_one(&old));
    assert!(!is_old(&old));

    let result = go(&old).unwrap_err().to_string();
    assert!(result.contains("project file"), "{result}");
    assert!(!has_moved(&old));
    assert_eq!(beside(&old), ["The Lamp"]);
}
