//! Typing on the page, with the real helper: `cargo build -p wros-page` makes it.
use super::*;
use std::time::{Duration, Instant};
use wros_wayland::image::PlacementKind;

const BODY: &str = "The rain had stopped an hour before Wren reached the archive, but the gravel still held it, every stone slick and bright under the one working lamp.\n\nShe *was* early.\n\n```typst\n#table(columns: 2)[Tide][Hour]\n```\n\nNobody looked up.\n";

struct Leaf {
    d: Desk,
    pictures: crate::display::FramePictures,
}

impl Leaf {
    fn open(tag: &str, w: u16, h: u16) -> Leaf {
        let root = book(tag, true);
        let scene = first_scene(&root);
        fs::write(&scene, BODY).unwrap();
        let mut d = Desk::open(root, w, h);
        d.app.focus = Focus::Editor;
        d.app.editor.place(0, 0);
        d.draw();
        Leaf {
            d,
            pictures: Vec::new(),
        }
    }

    fn draw(&mut self) {
        self.pictures.clear();
        let (app, pictures) = (&mut self.d.app, &mut self.pictures);
        self.d
            .term
            .draw(|f| {
                ui::draw_with_pictures(f, app, None, Some(pictures));
            })
            .unwrap();
    }

    /// Draw until the page shows what the scene says.
    fn settle(&mut self) {
        let until = Instant::now() + Duration::from_secs(90);
        loop {
            self.draw();
            if self.d.app.page_is_new() && !self.d.app.page_busy() {
                return;
            }
            assert!(Instant::now() < until, "no page: {}", self.d.app.msg);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Where the cursor is, in pixels, and how high.
    fn caret(&self) -> Option<(i32, i32, u32)> {
        self.pictures.iter().rev().find_map(|p| match p.kind {
            PlacementKind::Tint {
                x,
                y,
                width: 2,
                height,
                ..
            } => Some((x, y, height)),
            _ => None,
        })
    }

    fn at(&self) -> (usize, usize) {
        (self.d.app.editor.cy, self.d.app.editor.cx)
    }

    fn click(&mut self, x: i32, y: i32) {
        self.d.app.page_view.in_cell = Some(((x % 8) as u16, (y % 16) as u16));
        self.d.app.on_click((x / 8) as u16, (y / 16) as u16);
        self.d.app.drop_tree_drag();
    }
}

#[test]
fn what_is_typed_on_the_page_shows_at_once_and_is_the_scene() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-type", 120, 40);
    l.d.ctrl('p');
    l.settle();
    assert!(l.d.app.page_view.on, "{}", l.d.app.msg);
    let tiles = |l: &Leaf| l.pictures.iter().filter(|p| p.bitmap().is_some()).count();
    assert!(tiles(&l) > 2);

    // A click lands on the letter that is there, and the cursor with it.
    l.d.app.editor.place(2, 8);
    l.draw();
    let (x, y, high) = l.caret().expect("a cursor");
    l.d.app.editor.place(0, 0);
    l.draw();
    let first = l.caret().unwrap();
    assert!(first.1 < y && first.0 != x);
    l.click(x, y + high as i32 / 2);
    assert_eq!(l.at(), (2, 8));

    // Before the new page is here the letters are drawn, with the cursor after.
    l.d.key(KeyCode::Char('n'));
    l.d.key(KeyCode::Char('t'));
    l.draw();
    assert_eq!(l.d.app.editor.lines[2], "She *wasnt* early.");
    assert!(l.d.app.page_view.has_echo());
    assert!(l.caret().unwrap().0 > x + 8, "it moved on");
    l.settle();
    assert!(!l.d.app.page_view.has_echo());
    let moved = l.caret().unwrap();
    assert!(moved.0 > x + 8 && (moved.1 - y).abs() < 2);

    // One Undo for both ways to look at it.
    l.d.ctrl('z');
    l.d.ctrl('p');
    assert!(!l.d.app.page_view.on);
    assert_eq!(l.d.app.editor.text(), BODY);
}

#[test]
fn up_and_down_go_by_the_rows_of_the_page() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-rows", 120, 40);
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    let start = l.caret().unwrap();
    l.d.key(KeyCode::Down);
    l.draw();
    let next = l.caret().unwrap();
    // The first line of the paragraph is set in, and the second isn't as long
    // as in the text.
    assert_eq!(l.at().0, 0);
    assert!(l.at().1 > 20 && next.1 > start.1 + 10, "{:?}", l.at());
    l.d.key(KeyCode::End);
    let end = l.at();
    l.d.key(KeyCode::Home);
    assert!(l.at() < end);
    l.d.key(KeyCode::Up);
    l.draw();
    assert_eq!(l.caret().unwrap().1, start.1);

    // Selecting goes by them too.
    l.d.app.editor.place(0, 4);
    l.draw();
    l.d.press(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    let taken = l.d.app.editor.selected_text().unwrap();
    assert!(taken.starts_with("rain had") && taken.len() > 40, "{taken}");
    l.draw();
    let bands = l
        .pictures
        .iter()
        .filter(|p| matches!(p.kind, PlacementKind::Tint { rgba, .. } if rgba[3] != 255));
    assert_eq!(bands.count(), 2);
}

/// A letter, and Down right after it. The page with that letter isn't there yet,
/// and its rows are the ones the writer sees.
#[test]
fn down_right_after_a_letter_goes_by_the_rows_of_the_page() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-rows-soon", 120, 40);
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    l.d.app.editor.place(0, 8);
    l.draw();
    l.d.app.on_editor_key(Key::Char('x'));
    assert!(!l.d.app.page_is_new());
    l.d.app.on_editor_key(Key::Down);
    let soon = l.at();
    l.settle();
    l.d.app.editor.place(0, 9);
    l.draw();
    l.d.app.on_editor_key(Key::Down);
    assert_eq!(soon, l.at());
}

#[test]
fn what_the_page_cannot_change_opens_in_source() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-locked", 120, 40);
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    l.d.app.editor.place(4, 0);
    l.draw();
    l.d.key(KeyCode::Char('x'));
    assert_eq!(l.d.app.editor.text(), BODY);
    assert!(l.d.app.msg.contains("Enter opens it in Source"));
    l.d.key(KeyCode::Enter);
    assert_eq!(l.d.app.overlay, Overlay::Source);
    assert_eq!(l.d.app.editor.text(), BODY);
}

#[test]
fn r5_page_selection_cannot_change_locked_source() {
    if !shelf_home("page_view_ui_tests::r5_page_selection_cannot_change_locked_source") {
        return;
    }
    let mut l = Leaf::open("r5-page-selection", 120, 40);
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    let edits: [fn(&mut Desk); 7] = [
        |d: &mut Desk| d.app.on_editor_key(Key::Backspace),
        |d: &mut Desk| d.app.on_editor_key(Key::Char('x')),
        |d: &mut Desk| d.app.on_editor_key(Key::Enter),
        |d: &mut Desk| d.app.delete_word(false),
        |d: &mut Desk| d.app.cut(),
        |d: &mut Desk| d.app.paste("Another line"),
        |d: &mut Desk| {
            d.app
                .run_action(palette::Action::Format(crate::app::page::Format::NewLine))
        },
    ];
    for edit in edits {
        l.d.app.editor.select((2, 2), (8, 3));
        let selected = l.d.app.editor.selection();
        edit(&mut l.d);
        assert_eq!(l.d.app.editor.text(), BODY);
        assert_eq!(l.d.app.editor.selection(), selected);
        assert!(l.d.app.msg.contains("Enter opens it in Source"));
    }
    // Removing the line break beside the block would change its fence.
    l.d.app.editor.clear_selection();
    l.d.app.editor.place(3, 0);
    l.d.app.on_editor_key(Key::Delete);
    assert_eq!(l.d.app.editor.text(), BODY);
    l.d.app.editor.place(7, 0);
    l.d.app.on_editor_key(Key::Backspace);
    assert_eq!(l.d.app.editor.text(), BODY);
}

#[test]
fn without_a_helper_the_words_stay_on_the_screen() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-gone", 120, 40);
    let (asks, _asked) = std::sync::mpsc::channel();
    let (tell, told) = std::sync::mpsc::channel();
    let press = crate::page_worker::Press::with(asks, told);
    l.d.app.page_view.press_is(press);
    l.d.app.run_action(palette::Action::Page);
    l.draw();
    assert!(
        l.d.shows("The rain had stopped"),
        "the text, until there's a page"
    );
    tell.send(crate::page_worker::Told::Gone(
        "the page's helper stopped".into(),
    ))
    .unwrap();
    l.draw();
    assert!(l.d.app.msg.contains("your words are safe"));
    assert!(l.d.shows("The rain had stopped"));
    // It isn't asked again until something changes.
    l.draw();
    assert!(!l.d.app.page_busy());
    l.d.key(KeyCode::Char('x'));
    l.draw();
    assert!(l.d.app.page_busy());
    assert!(l.d.app.editor.lines[0].starts_with("xThe rain"));
}

#[test]
fn the_page_stands_beside_the_text() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-beside", 150, 40);
    l.d.app.run_action(palette::Action::PageBeside);
    l.settle();
    assert!(l.d.shows("Page · follows the cursor"));
    assert!(l.d.shows("The rain had stopped"), "the text is still there");
    assert!(l.pictures.iter().any(|p| p.bitmap().is_some()));
    // Keys are the text's.
    assert!(!l.d.app.on_page());
    l.d.app.run_action(palette::Action::PageBeside);
    l.draw();
    assert!(!l.d.shows("Page · follows the cursor"));
}

#[test]
fn a_heading_can_be_in_the_books_font() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-heading", 120, 40);
    let open = l.d.app.open.unwrap();
    l.d.app.editor = l.d.app.page_editor(
        "# The Harbour

Low tide.",
    );
    l.d.app.project.nodes[open].body = l.d.app.editor.text();
    let wide = |l: &Leaf| -> Vec<(u32, u32)> {
        let tiles = l.pictures.iter().filter_map(|p| p.bitmap());
        tiles.map(|b| b.size()).collect()
    };
    l.d.app.run_action(palette::Action::Headings);
    l.draw();
    assert_eq!(wide(&l), [(11 * 16, 32)], "the screen's letters, doubled");
    l.d.app.run_action(palette::Action::Headings);
    let until = Instant::now() + Duration::from_secs(90);
    loop {
        l.draw();
        if !l.d.app.page_busy() {
            break;
        }
        assert!(Instant::now() < until, "no letters");
        std::thread::sleep(Duration::from_millis(5));
    }
    let [(width, 32)] = wide(&l)[..] else {
        panic!("{:?}", wide(&l));
    };
    assert!((90..11 * 16).contains(&width), "{width}");
    // The cursor stands before the letter, and a click there finds it.
    l.d.app.editor.place(0, 6);
    l.draw();
    let (x, y, high) = l.caret().unwrap();
    assert_eq!(high, 32);
    l.d.app.editor.place(2, 0);
    l.draw();
    l.click(x, y + 20);
    assert_eq!(l.at(), (0, 6));
}

/// Pictures share one small budget.
static PAGE_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

const RED: &[u8] = include_bytes!("../tests/fixtures/red-30x20.png");

/// How many red dots the pictures on the screen have.
fn red(l: &Leaf) -> usize {
    let tiles = l.pictures.iter().filter_map(|p| p.bitmap());
    tiles
        .flat_map(|b| {
            let (width, height) = b.size();
            (0..width * height).filter_map(move |i| b.pixel(i % width, i / width))
        })
        .filter(|p| p[0] > 120 && p[1] < 80 && p[2] < 80)
        .count()
}

#[test]
fn a_picture_is_on_the_page_and_one_that_is_gone_is_said_in_words() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-picture", 120, 40);
    let folder = l.d.app.project.root.join("pictures");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("red.png"), RED).unwrap();
    for text in [
        "![The mill](pictures/red.png)",
        "![Gone](pictures/gone.png)",
    ] {
        l.d.app.editor.place(0, 0);
        l.d.key(KeyCode::Enter);
        l.d.app.editor.place(0, 0);
        l.d.app.paste(text);
    }
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    assert!(red(&l) > 100, "{}", l.d.app.msg);
    // The file goes: the page says so with the next key, and is still a page.
    fs::remove_file(folder.join("red.png")).unwrap();
    l.d.app.editor.place(4, 0);
    l.d.key(KeyCode::Char('x'));
    l.settle();
    assert_eq!(red(&l), 0);
}

#[test]
fn a_picture_goes_in_from_the_menu_and_shows_in_the_text() {
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("text-view-picture", 120, 40);
    let from = l.d.app.project.root.with_extension("photo.png");
    fs::write(&from, RED).unwrap();
    l.d.app.run_action(palette::Action::InsertPicture);
    l.draw();
    assert!(l.d.shows("INSERT PICTURE"), "{}", l.d.app.msg);
    l.d.typed("/nowhere/at/all.png");
    l.draw();
    assert!(l.d.shows("There's no picture there."));
    l.d.key(KeyCode::Enter);
    l.d.key(KeyCode::Enter);
    assert!(
        l.d.app.msg.starts_with("no picture put in"),
        "{}",
        l.d.app.msg
    );
    assert_eq!(l.d.app.editor.text().trim_end(), BODY.trim_end());

    l.d.key(KeyCode::Up);
    let long = "/nowhere/at/all.png".len();
    (0..long).for_each(|_| l.d.key(KeyCode::Backspace));
    crate::dispatch_event(
        &mut l.d.app,
        Event::Paste(from.display().to_string()),
        &mut l.d.armed,
    );
    l.draw();
    assert!(l.d.shows("There it is."));
    l.d.key(KeyCode::Enter);
    // The signs that would end the words can't be typed.
    l.d.typed("The [mill]");
    l.d.key(KeyCode::Enter);
    assert_eq!(l.d.app.overlay, Overlay::None, "{}", l.d.app.msg);
    let said = l.d.app.editor.lines[2].clone();
    assert!(said.starts_with("![The mill](pictures/"), "{said}");
    assert!(said.ends_with(".png)"));

    let until = Instant::now() + Duration::from_secs(90);
    while red(&l) == 0 {
        assert!(Instant::now() < until, "no picture: {}", l.d.app.msg);
        std::thread::sleep(Duration::from_millis(5));
        l.draw();
    }
    // Its own size: 30 dots by 20, in two rows under its words.
    assert_eq!(red(&l), 600);
    assert!(l.d.shows("The mill"));
    let rows = l.d.app.editor.layout(l.d.app.edit_width);
    assert_eq!(rows.iter().filter(|r| r.lower > 0).count(), 2);
    // With the signs showing, the line is only its text.
    l.d.app.run_action(palette::Action::Formatting);
    l.draw();
    assert_eq!(red(&l), 0);
    l.d.app.run_action(palette::Action::Formatting);
    l.d.ctrl('z');
    l.draw();
    assert_eq!(red(&l), 0);
    assert_eq!(l.d.app.editor.text().trim_end(), BODY.trim_end());
}

/// Typst leaves a note behind when the line with its number moves on, if that
/// line is in a block or is kept together with the ones after it.
#[test]
fn a_note_starts_on_the_page_of_its_number() {
    use crate::page_worker::places::{At, Places};
    use crate::page_worker::{Ask, Press, Told};
    use grimoire_core::export::page;
    const WORDS: &str = "The retained source explains the archival context and preserves its original account for later review. ";
    let _alone = PAGE_TESTS.lock().unwrap_or_else(|e| e.into_inner());
    let mut l = Leaf::open("page-view-notes", 120, 40);
    let open = l.d.app.open.unwrap();
    let press = Press::start(([255; 3], [0; 3])).unwrap();
    let mut wrong = Vec::new();
    for kind in ["", "> ", "- ", "{.center} ", "{.right} ", "### "] {
        for (before, long) in (0..10).flat_map(|b| [0, 3, 12].map(|n| (b, n))) {
            let mut parts = vec![WORDS.repeat(3); before];
            parts.push(format!("{kind}{WORDS}Seen[^one] and on."));
            parts.extend(vec![WORDS.repeat(3); 3]);
            parts.push(format!("[^one]: Said. {}", WORDS.repeat(1 + long * 3)));
            let text = parts.join("\n\n");
            l.d.app.project.nodes[open].body.clone_from(&text);
            let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
            let at = page::Open {
                scene: open,
                lines: &lines,
                line: 0,
            };
            let chapter = page::chapter(&l.d.app.project, &at, &|_| None, &|_| None).unwrap();
            press.ask(Ask::LayOut {
                turn: 1,
                typst: chapter.typst.clone(),
                pictures: Vec::new(),
            });
            let laid = match press.told.recv_timeout(Duration::from_secs(90)).unwrap() {
                Told::Laid(_, laid) => laid,
                Told::Unreadable(_, why) | Told::Gone(why) => panic!("{why}"),
                _ => panic!("not a page"),
            };
            let places = Places::new(&chapter, &laid.letters);
            let page = |line: usize, words: &str| {
                let col = lines[line].find(words).unwrap() + 1;
                let at = At {
                    scene: open,
                    line,
                    col,
                };
                places.caret(at).expect("it is on a page").page
            };
            let (number, note) = (page(before * 2, "Seen"), page(lines.len() - 1, "Said"));
            if number != note {
                wrong.push((kind, before, long, number, note));
            }
        }
    }
    assert!(wrong.is_empty(), "{} are apart: {wrong:?}", wrong.len());
}

fn review_leaf() -> Leaf {
    Leaf {
        d: review_desk(),
        pictures: Vec::new(),
    }
}

#[test]
fn r4_app_page_reacts_to_changes_outside_the_open_scene() {
    if !shelf_home("page_view_ui_tests::r4_app_page_reacts_to_changes_outside_the_open_scene") {
        return;
    }
    use crate::page_worker::{Ask, Press, Told};

    let mut l = review_leaf();
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    let (asks, asked) = std::sync::mpsc::channel();
    let (tell, told) = std::sync::mpsc::channel();
    l.d.app.page_view.press_is(Press::with(asks, told));

    l.d.app.editor.names = std::sync::Arc::new(std::collections::HashMap::from([(
        "tide".into(),
        "The Tide Table".into(),
    )]));
    assert!(!l.d.app.page_is_new());
    l.draw();
    let turn = asked
        .try_iter()
        .find_map(|ask| match ask {
            Ask::LayOut { turn, .. } => Some(turn),
            _ => None,
        })
        .unwrap();
    tell.send(Told::Unreadable(turn, "Bad page input".into()))
        .unwrap();
    l.draw();
    assert!(l.d.shows("last good page"));
    let scene = &l.d.app.project.nodes[l.d.app.open.unwrap()].path;
    fs::write(scene.with_file_name("02-Bank.md"), "There was a bank.\n").unwrap();
    l.d.app.reload_tree().unwrap();
    l.draw();
    assert!(asked.try_iter().any(|ask| matches!(
        ask, Ask::LayOut { typst, .. } if typst.contains("There was a bank.")
    )));
}

#[test]
fn r4_app_page_click_ignores_old_source_positions() {
    if !shelf_home("page_view_ui_tests::r4_app_page_click_ignores_old_source_positions") {
        return;
    }
    let mut l = Leaf::open("page-pointer-old", 120, 40);
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    l.d.app.editor.place(2, 8);
    l.draw();
    let (x, y, high) = l.caret().unwrap();
    let (asks, _asked) = std::sync::mpsc::channel();
    let (_tell, told) = std::sync::mpsc::channel();
    l.d.app
        .page_view
        .press_is(crate::page_worker::Press::with(asks, told));
    l.d.app.editor.place(0, 0);
    l.d.key(KeyCode::Enter);
    l.draw();
    let before = l.at();
    l.click(x, y + high as i32 / 2);
    assert_eq!(l.at(), before);
    assert!(l.d.shows("Updating the page"));
}

#[test]
fn r4_app_a_spelling_popup_routes_drags_to_text() {
    if !shelf_home("page_view_ui_tests::r4_app_a_spelling_popup_routes_drags_to_text") {
        return;
    }
    let mut l = Leaf::open("page-spelling-drag", 120, 40);
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    l.d.app.overlay = Overlay::Spelling {
        line: 0,
        start: 0,
        end: 3,
        word: "The".into(),
        suggestions: vec!["That".into()],
        sel: 0,
        inline: true,
    };
    l.draw();
    assert!(!l.d.app.on_page());
    let area = l.d.app.rect_editor;
    l.d.app.on_drag(area.x + 8, area.y);
    assert_eq!(l.d.app.editor.selected_text().as_deref(), Some("The rain"));
    assert_eq!(l.d.app.overlay, Overlay::None);
}
#[test]
fn desk_fix_disconnected() {
    if !shelf_home("page_view_ui_tests::desk_fix_disconnected") {
        return;
    }
    let mut l = review_leaf();
    let (asks, asked) = std::sync::mpsc::channel();
    drop(asked);
    let (_tell, told) = std::sync::mpsc::channel();
    l.d.app
        .page_view
        .press_is(crate::page_worker::Press::with(asks, told));
    l.d.app.run_action(palette::Action::Page);
    assert!(l.d.app.page_view.wanted(), "{}", l.d.app.msg);
    l.draw();
    assert!(!l.d.app.page_busy());
}
#[test]
fn the_page_recovers_when_the_reply_channel_closes() {
    if !shelf_home("page_view_ui_tests::the_page_recovers_when_the_reply_channel_closes") {
        return;
    }
    use crate::page_worker::{Ask, Laid, PageSize, Press, Told};
    for drawing in [false, true] {
        let mut l = review_leaf();
        let (asks, asked) = std::sync::mpsc::channel();
        let (tell, told) = std::sync::mpsc::channel();
        l.d.app.page_view.press_is(Press::with(asks, told));
        l.d.app.run_action(palette::Action::Page);
        l.draw();
        let turn = asked
            .try_iter()
            .find_map(|ask| match ask {
                Ask::LayOut { turn, .. } => Some(turn),
                _ => None,
            })
            .unwrap();
        if drawing {
            tell.send(Told::Laid(
                turn,
                Laid {
                    pages: vec![PageSize {
                        width: 612.0,
                        height: 720.0,
                        number: 1,
                    }],
                    letters: Vec::new(),
                },
            ))
            .unwrap();
            l.draw();
            assert!(asked.try_iter().any(|ask| matches!(ask, Ask::Draw { .. })));
        }
        assert!(l.d.app.page_view.busy());
        drop(tell);
        l.draw();
        assert!(!l.d.app.page_view.busy());
        assert!(l.d.app.msg.contains("page helper stopped"));
        let (asks, asked) = std::sync::mpsc::channel();
        let (_tell, told) = std::sync::mpsc::channel();
        l.d.app.page_view.press_is(Press::with(asks, told));
        l.d.app.editor.names = std::sync::Arc::new(std::collections::HashMap::from([(
            "tide".into(),
            "Tide Table".into(),
        )]));
        l.draw();
        assert!(
            asked
                .try_iter()
                .any(|ask| matches!(ask, Ask::LayOut { .. }))
        );
    }
}

#[test]
fn a_shorter_replacement_page_is_drawn_before_it_is_shown() {
    if !shelf_home("page_view_ui_tests::a_shorter_replacement_page_is_drawn_before_it_is_shown") {
        return;
    }
    use crate::page_worker::{Ask, Laid, PageSize, Press, Told};
    let mut l = review_leaf();
    let (asks, asked) = std::sync::mpsc::channel();
    let (tell, told) = std::sync::mpsc::channel();
    l.d.app.page_view.press_is(Press::with(asks, told));
    l.d.app.run_action(palette::Action::Page);
    let laid = |height| {
        let turn = asked
            .try_iter()
            .find_map(|ask| match ask {
                Ask::LayOut { turn, .. } => Some(turn),
                _ => None,
            })
            .unwrap();
        tell.send(Told::Laid(
            turn,
            Laid {
                pages: vec![PageSize {
                    width: 612.0,
                    height,
                    number: 1,
                }],
                letters: Vec::new(),
            },
        ))
        .unwrap();
    };
    l.draw();
    laid(4000.0);
    l.draw();
    let (turn, cuts) = asked
        .try_iter()
        .find_map(|ask| match ask {
            Ask::Draw { turn, cuts } => Some((turn, cuts)),
            _ => None,
        })
        .unwrap();
    tell.send(Told::Drawn(
        turn,
        cuts.into_iter()
            .map(|cut| (cut, vec![255; (cut.width * cut.height * 4) as usize]))
            .collect(),
    ))
    .unwrap();
    l.draw();
    let area = l.d.app.page_view.area;
    for _ in 0..40 {
        assert!(l.d.app.page_wheel(area.x, area.y, true));
    }
    l.d.app.editor.names = std::sync::Arc::new(std::collections::HashMap::from([(
        "tide".into(),
        "Tide Table".into(),
    )]));
    l.draw();
    laid(720.0);
    l.draw();
    assert!(!l.d.app.page_is_new());
    assert!(
        asked
            .try_iter()
            .any(|ask| matches!(ask, Ask::Draw { cuts, .. } if !cuts.is_empty()))
    );
}

#[test]
fn desk_fix_old_page() {
    if !shelf_home("page_view_ui_tests::desk_fix_old_page") {
        return;
    }
    let mut l = review_leaf();
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    let page = l
        .pictures
        .iter()
        .find_map(|picture| picture.bitmap().cloned())
        .expect("the page is visible before the edit");
    let (asks, asked) = std::sync::mpsc::channel();
    let (tell, told) = std::sync::mpsc::channel();
    l.d.app
        .page_view
        .press_is(crate::page_worker::Press::with(asks, told));
    l.d.key(KeyCode::Char('x'));
    l.draw();
    let turn = asked
        .try_iter()
        .find_map(|a| match a {
            crate::page_worker::Ask::LayOut { turn, .. } => Some(turn),
            _ => None,
        })
        .unwrap();
    tell.send(crate::page_worker::Told::Unreadable(
        turn,
        "bad input".into(),
    ))
    .unwrap();
    l.draw();
    l.d.app.msg.clear();
    l.draw();
    assert!(l.pictures.iter().any(|picture| {
        picture
            .bitmap()
            .is_some_and(|bitmap| std::sync::Arc::ptr_eq(bitmap, &page))
    }));
    assert!(l.d.shows("last good page"), "{}", l.d.screen());
}
#[test]
fn desk_fix_second_picture() {
    if !shelf_home("page_view_ui_tests::desk_fix_second_picture") {
        return;
    }
    let mut l = review_leaf();
    let root = &l.d.app.project.root;
    fs::create_dir_all(root.join("pictures")).unwrap();
    fs::write(root.join("pictures/ink.png"), RED).unwrap();
    let note = root.join("research/side.md");
    l.d.app.pair.available = true;
    choose_secondary(&mut l.d, &note);
    assert!(l.d.app.second_apart());
    l.d.app.editor.place(0, 0);
    l.d.app.paste("![Ink](pictures/ink.png)\n");
    l.draw();
    assert!(l.d.app.editor.pictures.contains_key("pictures/ink.png"));
}

#[test]
fn r2_app_echo_expires() {
    if !shelf_home("page_view_ui_tests::r2_app_echo_expires") {
        return;
    }
    let mut l = Leaf::open("echo-expires", 120, 40);
    l.d.ctrl('p');
    l.settle();
    let (asks, _asked) = std::sync::mpsc::channel();
    let (_tell, told) = std::sync::mpsc::channel();
    l.d.app
        .page_view
        .press_is(crate::page_worker::Press::with(asks, told));
    l.d.app.editor.place(2, 7);
    l.d.key(KeyCode::Char(' '));
    l.draw();
    assert!(l.d.app.page_view.has_echo());
    l.d.key(KeyCode::Enter);
    l.draw();
    assert!(!l.d.app.page_view.has_echo());
}

#[test]
fn r2_app_caret_leaves_echo() {
    if !shelf_home("page_view_ui_tests::r2_app_caret_leaves_echo") {
        return;
    }
    let mut l = Leaf::open("caret-echo", 120, 40);
    l.d.ctrl('p');
    l.settle();
    let (asks, _asked) = std::sync::mpsc::channel();
    let (_tell, told) = std::sync::mpsc::channel();
    l.d.app
        .page_view
        .press_is(crate::page_worker::Press::with(asks, told));
    l.d.app.editor.place(2, 8);
    l.d.key(KeyCode::Char('n'));
    l.draw();
    assert!(l.d.app.page_view.has_echo());
    let was = l.caret().unwrap();
    l.d.app.editor.place(0, 0);
    l.draw();
    assert_ne!(l.caret(), Some(was));
}

#[test]
fn r2_app_another_scene_gets_a_page() {
    if !shelf_home("page_view_ui_tests::r2_app_another_scene_gets_a_page") {
        return;
    }
    let mut l = review_leaf();
    let (asks, _asked) = std::sync::mpsc::channel();
    let (tell, told) = std::sync::mpsc::channel();
    l.d.app
        .page_view
        .press_is(crate::page_worker::Press::with(asks, told));

    l.d.app.run_action(palette::Action::Page);
    l.draw();
    tell.send(crate::page_worker::Told::Gone("stopped".into()))
        .unwrap();
    l.draw();
    assert!(!l.d.app.page_busy());
    let i = l.d.app.open.unwrap();
    l.d.app.project.nodes[i].path.set_file_name("Another.md");
    l.draw();
    assert!(l.d.app.page_busy());
}

#[test]
fn r3_app_page_turn() {
    if !shelf_home("page_view_ui_tests::r3_app_page_turn") {
        return;
    }
    use crate::page_worker::{Ask, Press};
    let mut l = review_leaf();
    let (asks, asked) = std::sync::mpsc::channel();
    let (_tell, told) = std::sync::mpsc::channel();
    l.d.app.page_view.press_is(Press::with(asks, told));
    let turn = || {
        asked
            .try_iter()
            .find_map(|a| match a {
                Ask::LayOut { turn, .. } => Some(turn),
                _ => None,
            })
            .unwrap()
    };
    l.d.app.run_action(palette::Action::Page);
    l.draw();
    let first = turn();
    l.d.key(KeyCode::Char('x'));
    l.d.app.run_action(palette::Action::PageBeside);
    l.draw();
    assert_ne!(turn(), first);
}

#[test]
fn r3_app_pending_lock() {
    if !shelf_home("page_view_ui_tests::r3_app_pending_lock") {
        return;
    }
    let mut l = Leaf::open("pending", 120, 40);
    l.d.app.run_action(palette::Action::Page);
    l.settle();
    let (asks, _asked) = std::sync::mpsc::channel();
    let (_tell, told) = std::sync::mpsc::channel();
    l.d.app
        .page_view
        .press_is(crate::page_worker::Press::with(asks, told));
    l.d.key(KeyCode::Enter);
    l.draw();
    let before = l.d.app.editor.text();
    l.d.app.editor.place(5, 0);
    l.d.key(KeyCode::Char('x'));
    assert_eq!(l.d.app.editor.text(), before);
}

#[test]
fn r3_app_draw_retry() {
    if !shelf_home("page_view_ui_tests::r3_app_draw_retry") {
        return;
    }
    use crate::page_worker::{Ask, Laid, PageSize, Press, Told};
    let mut l = review_leaf();
    let (asks, asked) = std::sync::mpsc::channel();
    let (tell, told) = std::sync::mpsc::channel();
    l.d.app.page_view.press_is(Press::with(asks, told));
    l.d.app.run_action(palette::Action::Page);
    l.draw();
    let turn = asked
        .try_iter()
        .find_map(|ask| match ask {
            Ask::LayOut { turn, .. } => Some(turn),
            _ => None,
        })
        .unwrap();
    drop(asked);
    tell.send(Told::Laid(
        turn,
        Laid {
            pages: vec![PageSize {
                width: 612.,
                height: 792.,
                number: 1,
            }],
            letters: vec![],
        },
    ))
    .unwrap();
    l.draw();
    let (asks, asked) = std::sync::mpsc::channel();
    let (_tell, told) = std::sync::mpsc::channel();
    l.d.app.page_view.press_is(Press::with(asks, told));
    l.draw();
    assert!(!l.d.app.page_busy());
    assert!(l.d.app.msg.contains("page helper stopped"));
    assert!(
        asked
            .try_iter()
            .all(|ask| !matches!(ask, Ask::LayOut { .. }))
    );
    l.d.key(KeyCode::Char('x'));
    l.draw();
    assert!(
        asked
            .try_iter()
            .any(|ask| matches!(ask, Ask::LayOut { .. }))
    );
}

#[test]
fn a_first_page_that_cant_be_laid_out_says_so() {
    if !shelf_home("page_view_ui_tests::a_first_page_that_cant_be_laid_out_says_so") {
        return;
    }
    use crate::page_worker::{Ask, Press, Told};
    let mut l = Leaf::open("page-first-fails", 150, 40);
    let (asks, asked) = std::sync::mpsc::channel();
    let (tell, told) = std::sync::mpsc::channel();
    l.d.app.page_view.press_is(Press::with(asks, told));
    l.d.app.run_action(palette::Action::PageBeside);
    l.draw();
    assert!(l.d.shows("Laying the page out"), "{}", l.d.screen());
    let turn = asked.try_iter().find_map(|ask| match ask {
        Ask::LayOut { turn, .. } => Some(turn),
        _ => None,
    });
    let bad = Told::Unreadable(turn.unwrap(), "Bad page input".into());
    tell.send(bad).unwrap();
    l.draw();
    // It stays after the message has gone.
    l.d.app.msg.clear();
    l.draw();
    assert!(!l.d.shows("Laying the page out"), "{}", l.d.screen());
    assert!(l.d.shows("can't be laid out"), "{}", l.d.screen());
    l.d.key(KeyCode::Char('x'));
    l.draw();
    assert!(l.d.shows("Laying the page out"), "{}", l.d.screen());
}
