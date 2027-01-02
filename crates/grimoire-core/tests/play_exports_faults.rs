//! What the random projects of `play_exports.rs` found, each in its fewest
//! steps. Every test here fails until its fault is fixed.
#![cfg(test)]

use grimoire_core::clean::{Block, Side};
use grimoire_core::editor::Editor;
use grimoire_core::export::{ExportOptions, export};
use grimoire_core::import;
use grimoire_core::project::Project;
use std::io::Read as _;
use std::path::{Path, PathBuf};

/// A project with that one scene, and its file of that kind.
fn exported(home: &Path, scene: &str, kind: &str) -> PathBuf {
    let chapter = home.join("book/manuscript/01-Rain");
    std::fs::create_dir_all(&chapter).unwrap();
    std::fs::write(chapter.join("01-Scene.md"), scene).unwrap();
    let options = ExportOptions {
        docx: kind == "docx",
        epub: kind == "epub",
        markdown: kind == "md",
        ..ExportOptions::default()
    };
    let project = Project::load(&home.join("book")).unwrap();
    let files = export(&project, &options).unwrap().files;
    let mut files = files.into_iter();
    files
        .find(|f| f.extension().is_some_and(|e| e == kind))
        .unwrap()
}

/// The paragraphs of a Word file.
fn paragraphs(file: &Path) -> Vec<String> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(file).unwrap()).unwrap();
    let mut xml = String::new();
    let mut part = zip.by_name("word/document.xml").unwrap();
    part.read_to_string(&mut xml).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let all = doc.descendants().filter(|n| n.tag_name().name() == "p");
    let words = |p: roxmltree::Node| -> String {
        let runs = p.descendants().filter(|n| n.tag_name().name() == "t");
        runs.filter_map(|t| t.text()).collect()
    };
    all.map(words).collect()
}

fn write(e: &mut Editor, words: &str) {
    for c in words.chars() {
        e.insert(c);
    }
}

/// A poem is a quotation, set to the right, with an empty line between two
/// verses. Export panics, whatever it goes out as. In the app that's a crash.
#[test]
fn a_poem_on_the_right_can_have_a_gap() {
    let mut e = Editor::from_scene("");
    e.clean = true;
    write(&mut e, "The lamp is out");
    e.newline();
    e.newline();
    write(&mut e, "The sea is in");
    e.select_all();
    e.set_paragraph(Some(Side::Right), Some(Block::Quote));
    let home = tempfile::tempdir().unwrap();
    let file = exported(home.path(), &e.text(), "docx");
    let words = paragraphs(&file).join(" ");
    assert!(words.contains("The lamp is out"), "{words}");
    assert!(words.contains("The sea is in"), "{words}");
}

/// `Shift-Enter` at the end of a line, and `Delete` there, bring up a line that
/// is set to the right. The page shows it on the right. Word gets its sign as
/// words: `{.right} two`.
#[test]
fn word_shows_no_sign_after_a_line_break() {
    let mut e = Editor::from_scene("one\n{.right} two");
    e.clean = true;
    e.place(0, 3);
    e.line_break();
    e.delete();
    let home = tempfile::tempdir().unwrap();
    let words = paragraphs(&exported(home.path(), &e.text(), "docx"));
    assert!(!words.iter().any(|w| w.contains('{')), "{words:#?}");
    let all = words.join(" ");
    assert!(all.contains("one") && all.contains("two"), "{words:#?}");
}

/// A paragraph ends with two spaces, and somewhere in the scene is a footnote.
/// In Word it's one paragraph with the next one, and if that is set in the
/// middle its sign is printed.
#[test]
fn two_spaces_at_the_end_of_a_paragraph_join_nothing_in_word() {
    let scene = "It rained.  \n{.center} The end[^1]\n\n[^1]: Of the book.\n";
    let home = tempfile::tempdir().unwrap();
    let words = paragraphs(&exported(home.path(), scene, "docx"));
    assert!(!words.iter().any(|w| w.contains('{')), "{words:#?}");
    assert!(words.iter().any(|w| w == "The end"), "{words:#?}");

    let scene = "It rained.  \nThe end[^1]\n\n[^1]: Of the book.\n";
    let home = tempfile::tempdir().unwrap();
    let words = paragraphs(&exported(home.path(), scene, "docx"));
    assert!(words.iter().any(|w| w == "The end"), "{words:#?}");
}

/// A line in the middle goes out as Markdown between two `<div>` tags. Brought
/// back in, the tags are words of the story.
#[test]
fn a_line_in_the_middle_comes_back_without_signs() {
    let home = tempfile::tempdir().unwrap();
    let file = exported(home.path(), "It rained.\n{.center} The end\n", "md");
    let new = home.path().join("back");
    import::make_book(&new, &import::read(&file).unwrap()).unwrap();
    let project = Project::load(&new).unwrap();
    let bodies: Vec<&str> = project.nodes.iter().map(|n| n.body.as_str()).collect();
    assert!(bodies.iter().any(|b| b.contains("The end")));
    assert!(!bodies.iter().any(|b| b.contains("div")), "{bodies:#?}");
}

/// "F*ck this sh*t," someone says, and the stars are words on the page. With a
/// footnote somewhere in the scene, Word and the EPUB leave both out and set
/// what's between them in italics, over the end of a paragraph too. If the next
/// one stands in the middle or on the right, its sign is printed as words.
#[test]
fn stars_that_are_words_stay_words_beside_a_footnote() {
    for (scene, want) in [
        (
            "“F*ck this sh*t,” he said.",
            vec!["“F*ck this sh*t,” he said."],
        ),
        (
            "It was 3*4 feet.\nHers was 5*6.",
            vec!["It was 3*4 feet.", "Hers was 5*6."],
        ),
        (
            "It was 3*4 feet.\n{.right} 5*6.",
            vec!["It was 3*4 feet.", "5*6."],
        ),
        (
            "He typed ` once.\nThen ` again.",
            vec!["He typed ` once.", "Then ` again."],
        ),
    ] {
        let mut page = Editor::from_scene(scene);
        page.clean = true;
        for (y, words) in want.iter().enumerate() {
            let there: String = page.face(y).letters().into_iter().collect();
            assert_eq!(there, *words, "on the page");
        }
        for note in ["", "\n\nIt rained.[^fn-1]\n\n[^fn-1]: In May."] {
            let home = tempfile::tempdir().unwrap();
            let there = paragraphs(&exported(home.path(), &format!("{scene}{note}"), "docx"));
            for words in &want {
                assert!(
                    there.iter().any(|p| p == words),
                    "{words:?} isn't in {there:#?}"
                );
            }
        }
    }
}

/// A heading ends in a number sign, `Apartment #`. The page shows it, and in
/// Word, the EPUB and Markdown it's gone.
#[test]
fn a_heading_keeps_its_last_number_sign() {
    let mut e = Editor::from_scene("## ");
    e.clean = true;
    e.place(0, 3);
    write(&mut e, "Apartment #");
    let there: String = e.face(0).letters().into_iter().collect();
    assert_eq!(there, "Apartment #");
    let home = tempfile::tempdir().unwrap();
    let words = paragraphs(&exported(home.path(), &e.text(), "docx"));
    assert!(words.iter().any(|w| w == "Apartment #"), "{words:#?}");
}

/// A heading of two lines, with `Shift-Enter` between them. In Markdown a
/// heading ends with its line, so there it reads `Tide\`, and the second line
/// is a paragraph below it. It comes back in that way too.
#[test]
fn a_heading_of_two_lines_has_no_backslash_in_markdown() {
    let mut e = Editor::from_scene("## Tide");
    e.clean = true;
    e.place(0, 7);
    e.line_break();
    write(&mut e, "and wind");
    let home = tempfile::tempdir().unwrap();
    let file = exported(home.path(), &e.text(), "md");
    let words = std::fs::read_to_string(&file).unwrap();
    assert!(!words.contains('\\'), "{words}");
    let heading = words.lines().find(|l| l.contains("Tide")).unwrap();
    assert!(heading.contains("and wind"), "{words}");
}

/// Other programs read more stars as italics than the page does, so stars that
/// are words have a backslash in the Markdown copy. It comes back in as typed.
#[test]
fn stars_that_are_words_are_words_in_the_markdown_copy() {
    let home = tempfile::tempdir().unwrap();
    let scene = "“F*ck this sh*t,” he said, *and left*.\n## Room 3*4*5 #";
    let file = exported(home.path(), scene, "md");
    let words = std::fs::read_to_string(&file).unwrap();
    assert!(
        words.contains(r"“F\*ck this sh\*t,” he said, *and left*."),
        "{words}"
    );
    assert!(words.contains(r"### Room 3\*4\*5 \#"), "{words}");
}
