use DeskView::{Outline, Read, Study, Write};

use super::*;

/// Write beside read, on the first desk.
fn state() -> State {
    State {
        available: true,
        mode: Mode::Pair,
        saved: Some(Layout::pair(Write, Read)),
        ..State::default()
    }
}

fn views(state: &State) -> Vec<DeskView> {
    state.saved.as_ref().unwrap().views()
}

#[test]
fn each_desk_keeps_its_views_and_an_empty_one_says_how_to_fill_it() {
    let mut desk = state();
    let why = desk.go_to_desk(1, Write).unwrap_err();
    assert!(why.contains("Super+Ctrl+Shift+2"), "{why}");
    assert_eq!((desk.desk(), desk.pending), (0, false));

    // Taking read there leaves Write alone here.
    assert_eq!(desk.take_to_desk(1, Read), Ok(Some(Read)));
    assert_eq!((desk.desk(), views(&desk)), (1, vec![Read]));
    assert_eq!((desk.mode, desk.pending), (Mode::Solo, true));
    assert_eq!(desk.desks_in_use(), [0, 1]);
    assert_eq!(desk.desk_with(Write), Some(0));

    desk.command(Command::OpenBeside(Outline), Read);
    assert_eq!(views(&desk), [Read, Outline]);
    assert_eq!(desk.go_to_desk(0, Outline), Ok(Some(Write)));
    assert_eq!((views(&desk), desk.mode), (vec![Write], Mode::Solo));
    assert_eq!(desk.go_to_desk(1, Write), Ok(Some(Outline)));
    assert_eq!((views(&desk), desk.mode), (vec![Read, Outline], Mode::Pair));
    assert_eq!(desk.go_to_desk(1, Outline), Ok(None));
}

#[test]
fn a_view_joins_the_ones_on_the_other_desk() {
    let mut desk = state();
    desk.take_to_desk(2, Read).unwrap();
    desk.go_to_desk(0, Read).unwrap();
    // The last view of a desk leaves nothing behind.
    assert_eq!(desk.take_to_desk(2, Write), Ok(Some(Write)));
    assert_eq!(views(&desk), [Read, Write]);
    assert_eq!(desk.desks_in_use(), [2]);
    assert!(desk.saved.as_ref().unwrap().valid());
}

#[test]
fn a_full_desk_takes_no_more_and_nothing_moves() {
    let mut desk = state();
    desk.command(Command::OpenBeside(Outline), Write);
    desk.command(Command::OpenBeside(Study), Write);
    desk.available = true;
    // Four on the first desk, and one on the second.
    desk.desks.others.insert(1, Layout::one(DeskView::Music));
    desk.go_to_desk(1, Write).unwrap();
    let before = (desk.desks.clone(), desk.saved.clone());
    assert_eq!(
        desk.take_to_desk(0, DeskView::Music),
        Err(LIMIT_VIEWS.into())
    );
    assert_eq!((desk.desks.clone(), desk.saved.clone()), before);
}

#[test]
fn the_epub_goes_along_with_read() {
    let mut desk = state();
    let hash = "a".repeat(64);
    desk.saved.as_mut().unwrap().book = Some(hash.clone());
    desk.take_to_desk(3, Read).unwrap();
    assert_eq!(desk.saved.as_ref().unwrap().book, Some(hash));
    desk.go_to_desk(0, Read).unwrap();
    assert_eq!(desk.saved.as_ref().unwrap().book, None);
}

#[test]
fn asking_for_a_view_goes_to_the_desk_it_is_on() {
    let mut desk = state();
    desk.take_to_desk(1, Read).unwrap();
    assert!(desk.switch(Read, Write));
    assert_eq!((desk.desk(), views(&desk)), (0, vec![Write]));
}

#[test]
fn when_sway_fails_the_desk_before_comes_back() {
    let mut desk = state();
    let before = (desk.desks.clone(), desk.saved.clone().unwrap());
    desk.take_to_desk(1, Read).unwrap();
    desk.go_back_to(&before.1);
    assert_eq!(desk.desks, before.0);

    // Two changes before sway answers, and only the first was shown.
    let mut desk = state();
    desk.take_to_desk(1, Read).unwrap();
    let shown = desk.saved.clone().unwrap();
    desk.go_to_desk(0, Read).unwrap();
    desk.go_back_to(&shown);
    desk.saved = Some(shown.clone());
    assert_eq!(desk.desk(), 1);
    assert!(desk.desks.valid(&shown));
    assert_eq!(desk.desk_with(Write), Some(0));
}

#[test]
fn a_view_taken_there_and_back_goes_to_the_desk_that_was_shown() {
    for shown in [0, 1] {
        let mut desk = state();
        let mut looks = vec![(desk.desks.clone(), desk.saved.clone().unwrap())];
        desk.take_to_desk(1, Read).unwrap();
        looks.push((desk.desks.clone(), desk.saved.clone().unwrap()));
        desk.take_to_desk(0, Read).unwrap();
        // Now neither look is the one that's there.
        desk.command(Command::OpenBeside(Outline), Read);
        let (desks, layout) = &looks[shown];
        desk.go_back_to(layout);
        assert_eq!(&desk.desks, desks, "after change {shown}");
    }
}

#[test]
fn desks_are_kept_for_each_screen_and_rc36_reads_the_one_in_front() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("desk.json");
    let mut desk = State {
        setup_key: "eDP-1:1280x800".into(),
        ..state()
    };
    desk.confirm_record(&path).unwrap();
    let one = std::fs::read_to_string(&path).unwrap();
    assert!(!one.contains("desks"), "{one}");

    desk.take_to_desk(1, Read).unwrap();
    desk.confirm_record(&path).unwrap();
    let record = super::super::read_record(&path).unwrap().unwrap();
    let front = record.setups["eDP-1:1280x800"].clone().unwrap();
    assert_eq!(front.views(), [Read]);
    let mut again = State {
        available: true,
        setup_key: "eDP-1:1280x800".into(),
        ..State::default()
    };
    again.use_project_records(dir.path(), &path, &dir.path().join("none"));
    assert_eq!((again.desk(), views(&again)), (1, vec![Read]));
    assert_eq!(again.views_on(0), [Write]);
    // A failure goes back to what was kept.
    again.go_to_desk(0, Read).unwrap();
    again.failed();
    assert_eq!((again.desk(), views(&again)), (1, vec![Read]));
}

#[test]
fn desks_that_share_a_view_are_not_believed() {
    let mut desks = Desks::default();
    desks.others.insert(1, Layout::one(Write));
    assert!(!desks.valid(&Layout::pair(Write, Read)));
    assert!(desks.valid(&Layout::pair(Outline, Read)));
    desks.others.insert(7, Layout::one(Study));
    assert!(!desks.valid(&Layout::pair(Outline, Read)));
}

#[test]
fn desk_fix_unique_views() {
    for open in [
        Command::OpenBeside(Write),
        Command::OpenBelow(Write),
        Command::ReplaceWith(Write),
        Command::PairWith(Write),
    ] {
        let mut desk = state();
        desk.take_to_desk(1, Read).unwrap();
        desk.command(Command::OpenBeside(Outline), Read);
        desk.command(open, Read);
        assert_eq!(views(&desk), [Read, Outline]);
    }
}

#[test]
fn r2_app_screen_edits_stay_on_their_desk() {
    let mut s = state();
    s.take_to_desk(1, Read).unwrap();
    s.queue_screen_edit(Command::OpenBeside(Study), Read);
    s.go_to_desk(0, Read).unwrap();
    assert!(s.edits_waiting_for_screens.is_empty());
}
