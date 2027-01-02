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

#[test]
fn a_picture_it_was_given_is_drawn_and_no_other() {
    const RED: &[u8] = include_bytes!("../../../tests/fixtures/red-30x20.png");
    let page = "#set page(width: 100pt, height: 100pt, margin: 0pt)
";
    let with = |name: &str| {
        format!(
            "{page}#image(\"/{name}\", width: 60pt, height: 40pt)
"
        )
    };
    let mut engine = Engine::new(Vec::new());
    assert!(engine.lay_out(&with("a.png")).is_err());
    engine.take_picture("a.png".into(), RED.to_vec());
    engine.lay_out(&with("a.png")).unwrap();
    let cut = Cut {
        page: 0,
        scale: 1.0,
        x: 0,
        y: 0,
        width: 100,
        height: 100,
    };
    let drawn = engine.draw(cut).unwrap();
    let at = |x: usize, y: usize| &drawn[(y * 100 + x) * 4..][..3];
    assert!(
        at(30, 20)[0] > 150 && at(30, 20)[1] < 80,
        "{:?}",
        at(30, 20)
    );
    assert_eq!(at(80, 80), [255, 255, 255]);
    assert!(engine.lay_out(&with("b.png")).is_err());
    engine.take_picture("c.png".into(), b"not a picture".to_vec());
    assert!(engine.lay_out(&with("c.png")).is_err());
}

#[test]
fn a_page_that_is_too_wide_to_draw_is_refused() {
    let mut engine = Engine::new(Vec::new());
    let page = "#set page(width: 1000000000pt, height: 0.1pt, margin: 0pt)\n";
    assert_eq!(engine.lay_out(page).unwrap().pages.len(), 1);
    let cut = Cut {
        page: 0,
        scale: 1.0,
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    assert!(engine.draw(cut).is_none());
}

#[test]
fn letters_that_are_scaled_say_how_big_they_are() {
    let mut engine = Engine::new(Vec::new());
    let page = "#set page(width: 200pt, height: 100pt, margin: 10pt)\n";
    let mut sizes = |words: &str| -> Vec<(f32, f32)> {
        let laid = engine.lay_out(&format!("{page}{words}\n")).unwrap();
        laid.letters.iter().map(|l| (l.width, l.size)).collect()
    };
    let plain = sizes("#\"ab\"");
    let big = sizes("#scale(x: 300%, y: 200%)[#\"ab\"]");
    assert_eq!((plain.len(), big.len()), (2, 2));
    for ((width, size), (wide, high)) in plain.into_iter().zip(big) {
        assert!((wide - width * 3.0).abs() < 0.01, "{width} {wide}");
        assert!((high - size * 2.0).abs() < 0.01, "{size} {high}");
    }
}

#[test]
fn a_chapter_with_too_many_letters_says_so_and_the_pages_stay() {
    let mut engine = Engine::new(Vec::new());
    engine.lay_out(CHAPTER).unwrap();
    let long = format!(
        "#set page(width: 400pt, height: auto, margin: 0pt)\n\
         #let some = block[#\"{}\"]\n\
         #for _ in range(180) {{ some }}\n",
        "lamplight ".repeat(1000)
    );
    let why = engine.lay_out(&long).map(|laid| laid.letters.len());
    assert_eq!(why, Err("the chapter is too long to show".to_string()));
    let cut = Cut {
        page: 1,
        scale: 1.0,
        x: 0,
        y: 0,
        width: 200,
        height: 100,
    };
    assert!(engine.draw(cut).is_some());
}

/// A camera held upright writes the photo lying down, and says so beside it.
#[test]
fn a_photo_kept_smaller_stays_the_right_way_up() {
    let mut photo = std::io::Cursor::new(Vec::new());
    // Red at its left, which is the top once it's turned.
    image::RgbImage::from_fn(400, 200, |x, _| {
        image::Rgb(if x < 200 {
            [220, 20, 20]
        } else {
            [20, 20, 220]
        })
    })
    .write_to(&mut photo, image::ImageFormat::Jpeg)
    .unwrap();
    let mut photo = photo.into_inner();
    let turned = [
        b"\xff\xe1\x00\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01".as_slice(),
        b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0",
    ];
    photo.splice(2..2, turned.concat());
    let (small, unpacked) = crate::engine::fitted(photo, 100);
    let small = image::load_from_memory(&small).unwrap().into_rgb8();
    assert_eq!(small.dimensions(), (50, 100));
    assert_eq!(unpacked, 50 * 100 * 3);
    let (top, bottom) = (small.get_pixel(25, 10).0, small.get_pixel(25, 90).0);
    assert!(top[0] > 180 && bottom[2] > 180, "{top:?} {bottom:?}");
}
