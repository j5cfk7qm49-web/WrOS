use crate::engine::{Cut, Engine};

const CHAPTER: &str = "#set page(width: 200pt, height: 100pt, margin: 10pt)\n\
    #set text(font: \"Libertinus Serif\", size: 10pt)\n\
    #par[#\"She \"#text(style: \"italic\")[#\"ran\"]#\" \\\"home\\\".\"]\n#pagebreak()\n#par[#\"End.\"]\n";

#[test]
fn every_letter_says_which_string_it_is_from() {
    let mut engine = Engine::new(Vec::new());
    let laid = engine.lay_out(CHAPTER).unwrap();
    assert_eq!(laid.pages.len(), 2);
    assert_eq!((laid.pages[0].width, laid.pages[0].height), (200.0, 100.0));
    let of = |string: &str| -> Vec<(u32, u32, u32)> {
        let piece = CHAPTER.find(string).unwrap() as u32;
        let from = laid.letters.iter().filter(|l| l.piece == piece);
        from.map(|l| (l.page, l.from, l.len)).collect()
    };
    assert_eq!(of("\"She \"").len(), 4);
    assert_eq!(of("\"ran\""), [(0, 0, 1), (0, 1, 1), (0, 2, 1)]);
    // Offsets count the letters as they read, not the signs that say them.
    assert_eq!(of("\" \\\"home\\\".\"").last(), Some(&(0, 7, 1)));
    assert_eq!(of("\"End.\"").first(), Some(&(1, 0, 1)));
    let xs: Vec<f32> = (laid.letters.iter())
        .filter(|l| l.page == 0)
        .map(|l| l.x)
        .collect();
    assert!(xs.is_sorted() && xs[0] >= 10.0, "{xs:?}");
}

#[test]
fn a_page_is_drawn_in_parts_that_fit_together() {
    let mut engine = Engine::new(Vec::new());
    let cut = |x, y, width, height| Cut {
        page: 0,
        scale: 2.0,
        x,
        y,
        width,
        height,
    };
    assert!(engine.draw(cut(0, 0, 10, 10)).is_none(), "nothing laid out");
    engine.lay_out(CHAPTER).unwrap();
    let whole = engine.draw(cut(0, 0, 400, 200)).unwrap();
    assert_eq!(whole.len(), 400 * 200 * 4);
    assert!(whole.chunks(4).any(|p| p[0] < 80), "there is ink on it");
    let half = engine.draw(cut(0, 100, 400, 100)).unwrap();
    assert_eq!(half, whole[400 * 100 * 4..]);
    assert!(
        engine.draw(cut(1, 0, 400, 200)).is_none(),
        "beyond its edge"
    );
    assert!(
        engine
            .draw(Cut {
                page: 9,
                ..cut(0, 0, 1, 1)
            })
            .is_none()
    );
    assert!(engine.draw(cut(0, 0, 0, 5)).is_none());
}

#[test]
fn what_cannot_be_read_says_why_and_the_pages_stay() {
    let mut engine = Engine::new(Vec::new());
    engine.lay_out(CHAPTER).unwrap();
    let why = engine.lay_out("#nothing-like-it").unwrap_err();
    assert!(why.contains("unknown variable"), "{why}");
    // No file, no package.
    assert!(engine.lay_out("#read(\"/etc/passwd\")").is_err());
    assert!(engine.lay_out("#import \"@preview/x:1.0.0\": *").is_err());
    let cut = Cut {
        page: 1,
        scale: 1.0,
        x: 0,
        y: 0,
        width: 200,
        height: 100,
    };
    assert!(engine.draw(cut).is_some());
    assert_eq!(engine.lay_out(CHAPTER).unwrap().pages.len(), 2);
}
