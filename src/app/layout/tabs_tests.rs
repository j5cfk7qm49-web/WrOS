use DeskView::{Outline, Read, Study, Write};

use super::super::CANNOT_CLOSE_LAST;
use super::*;

fn state(layout: Layout) -> State {
    State {
        available: true,
        mode: Mode::Pair,
        saved: Some(layout),
        ..State::default()
    }
}

/// Write, with read above Outline beside it.
fn nested() -> Layout {
    Layout {
        root: Node::container(
            Orientation::Horizontal,
            vec![
                Node::leaf(Write),
                Node::container(
                    Orientation::Vertical,
                    vec![Node::leaf(Read), Node::leaf(Outline)],
                ),
            ],
        ),
        focus: Outline,
        book: None,
        screens: Default::default(),
    }
}

fn row(views: &[DeskView]) -> Node {
    Node::container(
        Orientation::Horizontal,
        views.iter().copied().map(Node::leaf).collect(),
    )
}

fn tile(view: DeskView, split: Node) -> Node {
    Node::Leaf {
        view,
        tabs: Some(Box::new(Tabs {
            stacked: false,
            split,
        })),
    }
}

#[test]
fn r4_app_pair_with_keeps_tabs_and_can_be_loaded_again() {
    for (current, other, count) in [(Write, Read, 3), (Outline, Study, 4)] {
        let layout = Layout {
            root: Node::container(
                Orientation::Horizontal,
                vec![tile(Write, row(&[Write, Read])), Node::leaf(Outline)],
            ),
            focus: current,
            book: None,
            screens: Default::default(),
        };
        assert!(layout.valid());
        let mut desk = state(layout);
        assert_eq!(desk.command(Command::PairWith(other), current), None);
        let after = desk.saved.as_ref().unwrap();
        assert!(after.valid(), "{after:?}");
        assert_eq!(after.all_views().len(), count);
        assert!(after.tabs(Read).is_some());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("layout.json");
        super::super::save_record(&path, "default", Some(after)).unwrap();
        assert_eq!(
            super::super::load_record(&path, "default").as_ref(),
            Some(after)
        );
    }
}

#[test]
fn a_split_becomes_tabs_then_a_stack_and_comes_back_as_it_was() {
    let mut before = nested();
    if let Node::Container { shares, .. } = &mut before.root {
        *shares = vec![700, 300];
    }
    let mut desk = state(before.clone());
    desk.command(Command::NextShow, Outline);
    let layout = desk.saved.clone().unwrap();
    assert!(layout.valid());
    assert_eq!(layout.views(), [Write, Outline], "sway gets two tiles");
    assert_eq!(layout.all_views(), [Write, Read, Outline]);
    assert_eq!(layout.showing(), Show::Tabs);
    assert_eq!(desk.strip(Outline).unwrap().views(), [Read, Outline]);
    assert_eq!(desk.strip(Outline).unwrap().rows(), 1);
    assert!(desk.strip(Write).is_none());
    assert!(desk.pending);

    desk.command(Command::NextShow, Outline);
    assert_eq!(desk.saved.as_ref().unwrap().showing(), Show::Stack);
    assert_eq!(desk.strip(Outline).unwrap().rows(), 2);
    desk.command(Command::NextShow, Outline);
    assert_eq!(desk.saved, Some(before), "shares and all");
}

#[test]
fn next_view_and_the_view_keys_bring_a_tab_forward() {
    let mut desk = state(nested());
    desk.command(Command::Show(Show::Tabs), Outline);
    desk.command(Command::Other, Outline);
    assert_eq!(desk.saved.as_ref().unwrap().focus, Write);
    desk.command(Command::Other, Write);
    let layout = desk.saved.as_ref().unwrap();
    assert_eq!((layout.focus, layout.views()), (Read, vec![Write, Read]));

    assert!(
        desk.switch(Read, Outline),
        "it's in the layout, behind read"
    );
    let layout = desk.saved.as_ref().unwrap();
    assert_eq!(
        (layout.focus, layout.views()),
        (Outline, vec![Write, Outline])
    );
    // Asking to open one that's already there only goes to it.
    desk.command(Command::OpenBeside(Read), Outline);
    let layout = desk.saved.as_ref().unwrap();
    assert_eq!((layout.focus, layout.all_views().len()), (Read, 3));
}

#[test]
fn two_views_made_tabs_fill_the_screen_and_go_back_beside_each_other() {
    let mut desk = state(Layout::pair(Write, Read));
    desk.command(Command::NextShow, Write);
    assert_eq!(desk.mode, Mode::Solo);
    assert!(desk.alone_with_tabs(Write));
    assert_eq!(desk.strip(Write).unwrap().views(), [Write, Read]);
    assert!(
        desk.arrange_choices(Write)
            .contains(&Command::Show(Show::Stack))
    );

    assert!(desk.switch(Write, Read));
    assert_eq!(desk.mode, Mode::Solo);
    assert_eq!(desk.saved.as_ref().unwrap().focus, Read);

    // A view that isn't one of the tabs shows alone. The tabs wait.
    assert!(!desk.switch(Read, Study));
    assert!(desk.strip(Study).is_none());
    assert!(desk.arrange_choices(Study).is_empty());
    assert_eq!(desk.command(Command::Close, Study), Some(CANNOT_CLOSE_LAST));
    assert!(desk.switch(Study, Write));

    desk.command(Command::Show(Show::Split), Write);
    assert_eq!(desk.mode, Mode::Pair);
    assert_eq!(desk.saved.as_ref().unwrap().views(), [Write, Read]);
}

#[test]
fn a_view_opens_beside_a_tile_with_tabs() {
    let mut desk = state(Layout::pair(Write, Read));
    desk.command(Command::Show(Show::Tabs), Write);
    desk.command(Command::OpenBeside(Study), Write);
    let layout = desk.saved.as_ref().unwrap();
    assert_eq!(desk.mode, Mode::Pair);
    assert_eq!(layout.views(), [Write, Study]);
    assert_eq!(layout.all_views(), [Write, Read, Study]);
    // Folding them all together keeps every view once.
    desk.command(Command::Other, Write);
    desk.command(Command::Other, Read);
    assert_eq!(desk.saved.as_ref().unwrap().focus, Study);
    desk.command(Command::Show(Show::Tabs), Study);
    let layout = desk.saved.as_ref().unwrap();
    assert!(layout.valid());
    assert_eq!(layout.leaf_count(), 1);
    assert_eq!(layout.all_views(), [Write, Read, Study]);
}

#[test]
fn closing_closes_the_tab_that_shows_and_the_last_one_loses_the_strip() {
    let mut desk = state(nested());
    desk.command(Command::Show(Show::Tabs), Outline);
    desk.command(Command::Close, Outline);
    let layout = desk.saved.as_ref().unwrap();
    assert_eq!((layout.focus, layout.views()), (Read, vec![Write, Read]));
    assert!(desk.strip(Read).is_none());
    assert!(layout.valid());

    let mut alone = state(Layout::pair(Write, Read));
    alone.command(Command::Show(Show::Stack), Write);
    assert_eq!(alone.command(Command::Close, Write), None);
    assert_eq!(alone.saved.as_ref().unwrap().focus, Read);
    assert_eq!(alone.command(Command::Close, Read), Some(CANNOT_CLOSE_LAST));
}

#[test]
fn a_book_behind_another_tab_is_still_remembered() {
    let mut layout = nested();
    layout.book = Some("a".repeat(64));
    let mut desk = state(layout);
    desk.command(Command::Show(Show::Tabs), Outline);
    desk.command(Command::Other, Outline);
    desk.command(Command::OpenBeside(Study), Write);
    desk.command(Command::Close, Write);
    assert!(desk.saved.as_ref().unwrap().book.is_some());
}

#[test]
fn swapping_moves_the_whole_tile() {
    let mut desk = state(nested());
    desk.command(Command::Show(Show::Tabs), Outline);
    desk.command(Command::Swap, Outline);
    let layout = desk.saved.as_ref().unwrap();
    assert_eq!(layout.views(), [Outline, Write]);
    assert_eq!(layout.tabs(Outline).unwrap().views(), [Read, Outline]);
    assert!(layout.tabs(Write).is_none());
}

/// The tile is already inside a split inside a split, so its views can't be split again.
#[test]
fn a_split_that_no_longer_fits_stays_as_it_is_and_says_why() {
    let mut deep = Layout {
        root: Node::container(
            Orientation::Horizontal,
            vec![
                Node::leaf(Write),
                Node::container(
                    Orientation::Vertical,
                    vec![tile(Read, row(&[Read, Outline])), Node::leaf(Study)],
                ),
            ],
        ),
        focus: Read,
        book: None,
        screens: Default::default(),
    };
    assert!(deep.valid());
    deep.show(Show::Stack).unwrap();
    let before = deep.clone();
    assert_eq!(deep.show(Show::Split), Err(LIMIT_NESTING));
    assert_eq!(deep, before);
    // The key goes round to tabs then, so it never gets stuck.
    let mut desk = state(deep);
    assert_eq!(desk.command(Command::NextShow, Read), Some(LIMIT_NESTING));
    assert_eq!(desk.saved.as_ref().unwrap().showing(), Show::Tabs);
}

#[test]
fn records_with_tabs_are_checked_and_an_older_wros_can_read_them() {
    let mut desk = state(nested());
    desk.command(Command::Show(Show::Stack), Outline);
    let layout = desk.saved.unwrap();
    let json = serde_json::to_value(&layout).unwrap();
    let read: Layout = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(read, layout);

    // RC36's tiles had a view and nothing else.
    #[derive(serde::Deserialize)]
    #[serde(tag = "kind", rename_all = "kebab-case")]
    #[allow(dead_code)]
    enum Rc36 {
        Leaf {
            view: DeskView,
        },
        Container {
            orientation: Orientation,
            shares: Vec<u16>,
            children: Vec<Rc36>,
        },
    }
    assert!(serde_json::from_value::<Rc36>(json["root"].clone()).is_ok());
    let plain = serde_json::to_string(&nested()).unwrap();
    assert!(!plain.contains("tabs"), "nothing new without tabs: {plain}");

    let pair = |a, b| Node::container(Orientation::Horizontal, vec![a, b]);
    // One view, a view that isn't there, one that's there twice, tabs in tabs.
    let bad = [
        tile(Write, Node::leaf(Write)),
        tile(Study, row(&[Write, Read])),
        pair(tile(Write, row(&[Write, Read])), Node::leaf(Read)),
        tile(
            Write,
            pair(Node::leaf(Write), tile(Read, row(&[Read, Study]))),
        ),
    ];
    for root in bad {
        let layout = Layout {
            focus: root.views()[0],
            root,
            book: None,
            screens: Default::default(),
        };
        assert!(!layout.valid(), "{layout:?}");
    }
}

#[test]
fn r2_app_full_stack_can_show_tabs() {
    let mut l = Layout::one(Write);
    l.root = row(&[Write, Read, Outline, Study]);
    l.show(Show::Stack).unwrap();
    let mut desk = state(l);
    desk.command(Command::OpenBeside(DeskView::Help), Write);
    desk.switch(DeskView::Help, Write);
    assert_eq!(desk.saved.as_ref().unwrap().showing(), Show::Stack);
    assert!(
        desk.arrange_choices(Write)
            .contains(&Command::Show(Show::Tabs))
    );
}
