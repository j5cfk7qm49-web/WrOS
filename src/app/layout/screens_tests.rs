use DeskView::{Outline, Read, Study, Write};

use super::super::{Command, Direction, Mode};
use super::*;

const LAPTOP: &str = "eDP-1:1280x800";
const BOTH: &str = "HDMI-A-1:1920x1080+eDP-1:1280x800";

fn state() -> State {
    State {
        available: true,
        mode: Mode::Pair,
        setup_key: BOTH.into(),
        on: "eDP-1".into(),
        saved: Some(Layout::pair(Write, Read)),
        ..State::default()
    }
}

fn layout(state: &State) -> &Layout {
    state.saved.as_ref().unwrap()
}

#[test]
fn a_view_goes_to_the_next_screen_and_back() {
    let mut desk = state();
    let before = layout(&desk).clone();
    assert_eq!(desk.command(Command::ToScreen, Read), None);
    let there = layout(&desk).clone();
    assert!(there.valid() && there.on_two_screens());
    assert_eq!(there.screen_of(Read), Some("HDMI-A-1"));
    assert_eq!(there.screen_of(Write), Some("eDP-1"));
    // The windows are in the order of the screens, whoever has the keyboard.
    assert_eq!(there.views(), [Read, Write]);
    assert_eq!((there.focus, desk.mode), (Read, Mode::Pair));
    assert!(desk.switch(Read, Write));
    assert_eq!(layout(&desk).views(), [Read, Write]);
    assert_eq!(layout(&desk).trees(), there.trees());

    desk.switch(Write, Read);
    desk.command(Command::ToScreen, Read);
    let back = layout(&desk);
    assert!(!back.on_two_screens());
    assert_eq!(back.root, before.root);
}

#[test]
fn a_new_view_opens_on_the_screen_with_the_keyboard() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    desk.command(Command::OpenBelow(Outline), Read);
    assert_eq!(layout(&desk).screen_of(Outline), Some("HDMI-A-1"));
    desk.switch(Read, Write);
    desk.command(Command::OpenBeside(Study), Write);
    assert_eq!(layout(&desk).screen_of(Study), Some("eDP-1"));
    assert_eq!(layout(&desk).leaf_count(), 4);
    assert!(layout(&desk).valid());
}

#[test]
fn the_arrow_keys_go_from_screen_to_screen() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    // Without sizes from sway, screens are side by side by name.
    desk.command(Command::FocusDirection(Direction::Right), Read);
    assert_eq!(layout(&desk).focus, Write);
    assert!(layout(&desk).valid());
    desk.command(Command::Swap, Write);
    assert_eq!(layout(&desk).screen_of(Write), Some("HDMI-A-1"));
    assert_eq!(layout(&desk).screen_of(Read), Some("eDP-1"));
    assert_eq!(layout(&desk).focus, Write);
    assert!(layout(&desk).valid());
}

#[test]
fn closing_the_last_view_of_a_screen_goes_to_the_other() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    assert_eq!(desk.command(Command::Close, Read), None);
    assert_eq!(layout(&desk).views(), [Write]);
    assert_eq!(layout(&desk).screen_of(Write), Some("eDP-1"));
    assert_eq!((layout(&desk).focus, desk.mode), (Write, Mode::Solo));
}

#[test]
fn one_view_alone_can_change_screens() {
    let mut desk = State {
        mode: Mode::Solo,
        saved: None,
        ..state()
    };
    desk.command(Command::ToScreen, Write);
    assert_eq!(layout(&desk).screen_of(Write), Some("HDMI-A-1"));
    assert_eq!((desk.mode, desk.pending), (Mode::Solo, true));
}

#[test]
fn a_second_view_opens_on_the_screen_where_the_first_went() {
    for open in [Command::OpenBeside(Read), Command::OpenBelow(Read)] {
        let mut desk = State {
            mode: Mode::Solo,
            saved: None,
            ..state()
        };
        desk.command(Command::ToScreen, Write);
        assert_eq!(desk.command(open, Write), None);
        assert_eq!(layout(&desk).views(), [Write, Read]);
        assert_eq!(layout(&desk).screen_of(Write), Some("HDMI-A-1"));
        assert_eq!(layout(&desk).screen_of(Read), Some("HDMI-A-1"));
        assert_eq!(desk.mode, Mode::Pair);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn r5_transferring_a_view_uses_its_new_screen_for_directional_focus() {
    let mut desk = State {
        setup_key: "A:100x100+B:100x100+C:100x100".into(),
        saved: Some(Layout {
            screens: Screens {
                here: "C".into(),
                away: BTreeMap::from([("B".into(), Node::leaf(Read))]),
            },
            ..Layout::one(Write)
        }),
        ..state()
    };
    let rect = |x| super::super::ViewRect {
        x,
        y: 0,
        width: 100,
        height: 100,
    };
    desk.confirm_rects(
        &layout(&desk).clone(),
        vec![(Read, rect(100)), (Write, rect(200))],
    );
    assert_eq!(desk.command(Command::ToScreen, Write), None);
    assert_eq!(layout(&desk).screen_of(Write), Some("A"));
    desk.command(Command::FocusDirection(Direction::Right), Write);
    assert_eq!(layout(&desk).focus, Read);
}

#[test]
fn with_one_screen_there_is_nowhere_to_go() {
    let mut desk = State {
        setup_key: LAPTOP.into(),
        ..state()
    };
    assert!(!desk.desk_choices().contains(&Command::ToScreen));
    let said = desk.command(Command::ToScreen, Read).unwrap();
    assert!(said.contains("one screen"), "{said}");
    assert!(state().desk_choices().contains(&Command::ToScreen));
}

#[test]
fn a_screen_that_isnt_connected_is_left_out() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    let kept = layout(&desk).clone();

    let mut laptop = kept.clone();
    laptop.go_to(Write);
    laptop.fit(LAPTOP);
    assert_eq!(laptop.views(), [Write]);
    assert!(laptop.valid());

    // What is on the screen that's left stays there, also when the keyboard was on the
    // other one.
    let mut laptop = kept.clone();
    assert_eq!(laptop.focus, Read);
    laptop.fit(LAPTOP);
    assert_eq!((laptop.views(), laptop.focus), (vec![Write], Write));
    assert_eq!(laptop.screen_of(Write), Some("eDP-1"));
    assert!(laptop.valid());

    // A view alone moves over when its own screen is the one that went.
    let mut laptop = kept.clone();
    laptop.screens.away.clear();
    laptop.fit(LAPTOP);
    assert_eq!(laptop.screen_of(Read), Some("eDP-1"));

    let mut same = kept.clone();
    same.fit(BOTH);
    assert_eq!(same, kept);
    let json = serde_json::to_string(&kept).unwrap();
    assert_eq!(serde_json::from_str::<Layout>(&json).unwrap(), kept);
    assert!(
        !serde_json::to_string(&state().saved)
            .unwrap()
            .contains("screens")
    );
}

#[test]
fn a_name_that_could_be_a_command_isnt_believed() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    let mut kept = layout(&desk).clone();
    assert!(kept.valid());
    kept.screens.here = "x\"; exec sh; \"".into();
    assert!(!kept.valid());
}

#[test]
fn desk_fix_restore_screens() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("desk.json");
    super::super::save_record(&path, BOTH, desk.saved.as_ref()).unwrap();
    assert_eq!(
        super::super::load_record(&path, super::super::DEFAULT_SETUP),
        desk.saved
    );
}
#[test]
fn desk_fix_swap_tabs() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    desk.command(Command::OpenBelow(Outline), Read);
    assert!(desk.switch(Read, Outline));
    desk.command(Command::NextShow, Outline);
    assert!(layout(&desk).tabs(Outline).is_some());
    desk.command(Command::Swap, Outline);
    let moved = layout(&desk);
    assert_eq!(moved.screen_of(Outline), Some("eDP-1"));
    assert_eq!(moved.screen_of(Read), Some("eDP-1"));
    assert!(moved.valid());
}

#[cfg(target_os = "linux")]
#[test]
fn r3_app_swap() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    assert!(desk.switch(Read, Write));
    let rect = |x| super::super::ViewRect {
        x,
        y: 0,
        width: 100,
        height: 100,
    };
    desk.confirm_rects(
        &layout(&desk).clone(),
        vec![(Read, rect(0)), (Write, rect(100))],
    );
    desk.command(Command::SwapDirection(Direction::Left), Write);
    assert_eq!(layout(&desk).screen_of(Write), Some("HDMI-A-1"));
    desk.command(Command::FocusDirection(Direction::Right), Write);
    assert_eq!(layout(&desk).focus, Read);
}

#[test]
fn r3_app_fifth_tile() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    desk.command(Command::OpenBelow(Outline), Read);
    desk.command(Command::NextShow, Read);
    assert!(layout(&desk).tabs(Read).is_some());
    assert!(desk.switch(Read, Write));
    desk.command(Command::OpenBeside(Study), Write);
    desk.command(Command::OpenBeside(DeskView::Second), Write);
    assert_eq!(layout(&desk).leaf_count(), 4);
    assert!(desk.switch(Write, Read));
    let before = layout(&desk).clone();
    assert_eq!(
        desk.command(Command::ToScreen, Read),
        Some(super::super::LIMIT_VIEWS)
    );
    assert_eq!(layout(&desk), &before);
}

#[test]
fn a_view_on_the_other_screen_is_not_opened_twice() {
    let mut desk = state();
    desk.command(Command::OpenBeside(Outline), Read);
    desk.switch(Read, Outline);
    desk.command(Command::ToScreen, Outline);
    desk.switch(Outline, Write);
    assert_eq!(layout(&desk).root.leaf_count(), 2);
    assert_eq!(layout(&desk).screen_of(Outline), Some("HDMI-A-1"));
    desk.command(Command::PairWith(Outline), Write);
    assert!(layout(&desk).valid(), "{:?}", layout(&desk).views());
    assert_eq!(layout(&desk).leaf_count(), 3);
    assert_eq!(layout(&desk).focus, Outline);
}

/// The same for one that waits behind another there.
#[test]
fn a_hidden_tab_on_the_other_screen_is_not_opened_twice() {
    let mut desk = state();
    desk.command(Command::ToScreen, Read);
    desk.command(Command::OpenBelow(Outline), Read);
    desk.command(Command::NextShow, Read);
    assert!(layout(&desk).tabs(Read).is_some());
    let hidden = if layout(&desk).contains(Outline) {
        Read
    } else {
        Outline
    };
    assert!(!layout(&desk).contains(hidden) && layout(&desk).holds(hidden));
    let front = layout(&desk).focus;
    assert!(desk.switch(front, Write));
    desk.command(Command::OpenBeside(Study), Write);
    assert!(desk.switch(layout(&desk).focus, Write) || layout(&desk).focus == Write);
    desk.command(Command::PairWith(hidden), Write);
    assert!(layout(&desk).valid(), "{:?}", layout(&desk).views());
    assert!(layout(&desk).contains(Study), "its place was taken");
    assert_eq!(layout(&desk).focus, hidden);
}
