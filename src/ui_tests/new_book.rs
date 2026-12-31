//! Starting a new book: the box, its picture of the outline, and what the
//! writer finds when it opens.

use super::*;

/// The box over a book called `tag`, and the folder new books go in.
fn new_book_desk(tag: &str, w: u16, h: u16) -> (Desk, PathBuf) {
    let root = book(tag, true);
    // Beside the project: WrOS makes no project inside another.
    let books =
        std::env::temp_dir().join(format!("grimoire-ui-{tag}-shelf-{}", std::process::id()));
    let _ = fs::remove_dir_all(&books);
    fs::create_dir_all(&books).unwrap();
    let mut d = Desk::open(root, w, h);
    d.app.books_home.clone_from(&books);
    d.app.run_action(palette::Action::NewBook);
    d.draw();
    (d, books)
}

/// The outline's rows, as they stand in the box beside the form.
fn drawn_outline(d: &Desk) -> Vec<String> {
    let rows = d.rows();
    let top = rows
        .iter()
        .position(|r| r.contains("What you start with"))
        .expect("the outline is drawn");
    let from = rows[top].find("What you start with").unwrap();
    let from = rows[top][..from].chars().count();
    rows[top + 1..]
        .iter()
        .map(|r| {
            let seen: String = r.chars().skip(from).take(26).collect();
            seen.trim_end().to_string()
        })
        .take_while(|r| !r.contains('─'))
        .filter(|r| !r.is_empty())
        .collect()
}

fn made(d: &Desk) -> Vec<String> {
    let p = &d.app.project;
    p.nodes
        .iter()
        .filter(|n| n.in_manuscript)
        .map(|n| n.title.clone())
        .collect()
}

#[test]
fn the_outline_beside_the_name_is_the_book_that_gets_made() {
    let (mut d, _) = new_book_desk("new-picture", 120, 35);
    assert_eq!(
        drawn_outline(&d),
        [
            "▾ Part One",
            "  ▾ Chapter One",
            "      Scene One",
            "      Scene Two",
            "      Scene Three",
            "  ▸ Chapter Two",
            "  …",
            "▸ Part Two",
            "▸ Part Three",
            "27 chapters, 81 scenes",
            "aiming for 80,000 words",
        ],
        "{}",
        d.screen()
    );
    // Another word for the big pieces, and the picture says so at once.
    d.key(KeyCode::Down);
    d.key(KeyCode::Down);
    d.key(KeyCode::Right);
    assert!(drawn_outline(&d).contains(&"▸ Act Three".to_string()));
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.meta.part_word(), "Act");
    let made = made(&d);
    let parts: Vec<&String> = made.iter().filter(|t| t.starts_with("Act ")).collect();
    assert_eq!(parts, ["Act One", "Act Two", "Act Three"], "{made:?}");
    assert_eq!(made.iter().filter(|t| t.starts_with("Scene ")).count(), 81);
}

#[test]
fn a_shape_without_big_pieces_has_no_row_for_them() {
    let (mut d, _) = new_book_desk("new-shapes", 120, 35);
    assert!(d.shows("Split into"));
    let tall = d.place("START A NEW PROJECT").unwrap();
    d.key(KeyCode::Down);
    d.key(KeyCode::Right);
    assert!(
        d.shows("A beginning, a middle and an end"),
        "{}",
        d.screen()
    );
    assert!(!d.shows("Split into"), "{}", d.screen());
    assert_eq!(
        d.place("START A NEW PROJECT").unwrap(),
        tall,
        "the box stays where it is as its rows come and go"
    );
    d.key(KeyCode::Char(' '));
    assert!(d.shows("Three parts of ten poems"), "{}", d.screen());
    assert!(d.shows("30 poems") && d.shows("Split into"));
    // Round to the last one, the other way.
    d.keys(&[KeyCode::Left; 3]);
    assert!(d.shows("An empty manuscript."), "{}", d.screen());
    assert!(d.shows("to make the first scene."));
    d.key(KeyCode::Left);
    assert!(d.shows("MLA 9"), "{}", d.screen());
    assert_eq!(
        drawn_outline(&d)[..3],
        ["  Introduction", "  Body", "  Conclusion"]
    );
    assert!(d.shows("3 sections"));
    d.keys(&[KeyCode::Right; 2]);
    assert!(d.shows("Split into"));
}

/// Each of WrOS's shapes, made from the box: the picture beside its name is
/// the outline that turns up.
#[test]
fn every_shape_is_made_as_its_drawn_in_the_box() {
    if !shelf_home("new_book::every_shape_is_made_as_its_drawn_in_the_box") {
        return;
    }
    for (n, shape) in project::Template::ALL.into_iter().enumerate() {
        let shelf = tempfile::tempdir().unwrap();
        let books = shelf.path();
        let mut d = Desk::open(book(&format!("new-each-{n}"), true), 120, 35);
        d.app.books_home = books.to_path_buf();
        d.app.run_action(palette::Action::NewBook);
        d.draw();
        d.typed("Tides");
        d.key(KeyCode::Down);
        d.keys(&vec![KeyCode::Right; n]);
        assert!(d.shows(shape.name()), "{}", d.screen());
        d.key(KeyCode::Enter);
        assert_eq!(d.app.overlay, Overlay::None, "{shape:?}: {}", d.app.msg);
        assert_eq!(d.app.project.meta.title, "Tides");
        assert!(d.said().contains("Tides is ready"), "{}", d.screen());
        assert!(books.join("Tides/manuscript").is_dir());
        let drawn = shape.shape().calling_parts("Part");
        let scenes: usize = drawn
            .parts
            .iter()
            .flat_map(|p| &p.chapters)
            .map(|c| c.scenes.len())
            .sum();
        let nodes = d.app.project.nodes.iter();
        let written = nodes.filter(|n| n.in_manuscript && n.kind == project::Kind::Scene);
        assert_eq!(written.count(), scenes, "{shape:?}");
        let mut expected = Vec::new();
        for part in &drawn.parts {
            let part_depth = usize::from(part.title.is_some());
            if let Some(title) = &part.title {
                expected.push((1, project::Kind::Container, title.as_str()));
            }
            for chapter in &part.chapters {
                let chapter_depth = usize::from(!chapter.title.is_empty());
                if chapter_depth > 0 {
                    expected.push((
                        part_depth + 1,
                        project::Kind::Container,
                        chapter.title.as_str(),
                    ));
                }
                for scene in &chapter.scenes {
                    expected.push((
                        part_depth + chapter_depth + 1,
                        project::Kind::Scene,
                        scene.title.as_str(),
                    ));
                }
            }
        }
        let manuscript = books.join("Tides/manuscript");
        let actual: Vec<_> = d
            .app
            .project
            .nodes
            .iter()
            .filter_map(|node| {
                let path = node.path.strip_prefix(&manuscript).ok()?;
                let depth = path.components().count();
                (depth != 0).then_some((depth, node.kind, node.title.as_str()))
            })
            .collect();
        assert_eq!(actual, expected, "{shape:?}");
    }
}

#[test]
fn a_book_without_a_name_yet_is_untitled() {
    let (mut d, books) = new_book_desk("new-untitled", 80, 24);
    assert!(d.shows("It's Untitled"), "{}", d.screen());
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.meta.title, "Untitled", "{}", d.screen());
    d.app.run_action(palette::Action::NewBook);
    d.draw();
    d.key(KeyCode::Enter);
    assert!(books.join("Untitled/manuscript").is_dir());
    assert!(
        books.join("Untitled 2/manuscript").is_dir(),
        "a second one stands beside it"
    );
}

#[test]
fn a_name_keeps_the_marks_a_folder_cannot_have() {
    let (mut d, books) = new_book_desk("new-marks", 120, 35);
    d.typed("Who Goes There?");
    assert!(d.said().contains("It'll live in"), "{}", d.screen());
    d.key(KeyCode::Enter);
    assert_eq!(
        d.app.project.meta.title,
        "Who Goes There?",
        "{}",
        d.screen()
    );
    assert!(books.join("Who Goes There/manuscript").is_dir());

    // The same name again is the same book, not a second one.
    d.app.run_action(palette::Action::NewBook);
    d.draw();
    d.typed("Who Goes There?");
    assert!(
        d.said().contains("There's already a project there"),
        "{}",
        d.screen()
    );
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.meta.title, "Who Goes There?");
    assert_eq!(fs::read_dir(&books).unwrap().count(), 1);
}

#[test]
fn every_row_of_the_new_book_box_takes_a_click() {
    let (mut d, _) = new_book_desk("new-mouse", 120, 35);
    d.click_on("Novel ");
    assert!(d.shows("3 chapters, 9 scenes"), "{}", d.screen());
    d.click_on("◂ Short story");
    d.click_on("Books");
    assert!(
        drawn_outline(&d).contains(&"▸ Book Two".to_string()),
        "{}",
        d.screen()
    );
    d.click_on("Name");
    d.typed("Tides");
    d.click_on("Enter start it");
    assert_eq!(d.app.project.meta.title, "Tides", "{}", d.screen());
    assert_eq!(d.app.project.meta.part_word(), "Book");
}

#[test]
fn the_new_book_box_fits_every_window() {
    for (w, h) in [(200, 60), (120, 35), (80, 24), (60, 20), (44, 16)] {
        let (mut d, _) = new_book_desk(&format!("new-fits-{w}"), w, h);
        for _ in 0..3 {
            for words in ["START A NEW PROJECT", "Name", "Shape", "Enter"] {
                assert!(d.shows(words), "{words} at {w}x{h}\n{}", d.screen());
            }
            d.key(KeyCode::Down);
        }
        assert_eq!(
            d.shows("What you start with"),
            w >= 80,
            "{w}x{h}\n{}",
            d.screen()
        );
        d.key(KeyCode::Esc);
        assert_eq!(d.app.overlay, Overlay::None);
    }
}

#[test]
fn what_is_pasted_goes_to_the_name_and_changes_no_choice() {
    let (mut d, _) = new_book_desk("new-paste", 120, 35);
    d.key(KeyCode::Down);
    d.app.paste_overlay("The Long Way Down");
    d.draw();
    let Overlay::NewBook { buf, shape, .. } = &d.app.overlay else {
        panic!("{}", d.screen())
    };
    assert_eq!(buf, "The Long Way Down");
    assert_eq!(*shape, project::Template::Novel);
}

#[test]
fn a_paste_never_turns_a_choice_in_a_box() {
    let mut d = Desk::open(book("paste-choice", true), 120, 35);
    let kept = d.app.project.nodes[d.app.open.unwrap()].status.clone();
    d.app.run_action(palette::Action::Details);
    d.draw();
    assert!(d.shows("SCENE DETAILS"), "{}", d.screen());
    let before = d.app.overlay.clone();
    d.app.paste_overlay("one two three");
    d.draw();
    assert_eq!(d.app.overlay, before, "the pasted spaces turned the status");
    d.key(KeyCode::Enter);
    assert_eq!(d.app.project.nodes[d.app.open.unwrap()].status, kept);
}

#[test]
fn a_title_page_is_put_into_the_book_from_its_details() {
    let mut d = Desk::open(book("page-details", true), 120, 35);
    let page = d
        .app
        .project
        .nodes
        .iter()
        .position(|n| n.area == project::Area::FrontMatter && n.kind == project::Kind::Scene)
        .expect("a new book has a title page");
    let path = d.app.project.nodes[page].path.clone();
    let compiled = |d: &Desk| {
        let n = d.app.project.nodes.iter().find(|n| n.path == path);
        n.expect("the page is still there").compile
    };
    assert!(!compiled(&d), "it starts out of the book");
    focus_on(&mut d, Focus::Tree);
    for n in &mut d.app.project.nodes {
        n.expanded = n.area == project::Area::FrontMatter;
    }
    d.app.refresh_visible();
    d.app.sel = d.app.visible.iter().position(|&i| i == page).unwrap();
    d.key(KeyCode::Char('i'));
    assert!(d.shows("PAGE DETAILS"), "{}", d.screen());
    assert!(!d.shows("Point of view"), "{}", d.screen());
    d.key(KeyCode::Right);
    d.key(KeyCode::Enter);
    assert!(compiled(&d), "{}", d.screen());
    assert!(d.app.commit_saves());
    let text = fs::read_to_string(&path).unwrap();
    // The page itself tells the writer about "compile: false": only the lines
    // above its text count.
    let details = text.split("---").nth(1).expect("the page has details");
    assert!(!details.contains("compile: false"), "{text}");
    d.ctrl('z');
    assert!(!compiled(&d), "and undo takes it out again: {}", d.screen());
}
