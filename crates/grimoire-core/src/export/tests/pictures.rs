//! A picture on a line of its own, in every format.
use super::*;
use crate::pictures::samples;

const PLAIN: &str = "Before.\n\n![The \"old\" mill](pictures/mill.png)\n\n\
                     {.right} ![](pictures/turned.jpg)\n\nIn ![a](pictures/mill.png) line.\n";

/// The scene, and the same one with a footnote, which other code writes.
fn both() -> [(&'static str, String); 2] {
    let noted = format!("{PLAIN}\nNoted[^a].\n\n[^a]: A note.\n");
    [("pictures", PLAIN.to_string()), ("pictures-noted", noted)]
}

fn with_pictures(tag: &str, text: &str) -> PathBuf {
    let d = flat_book(tag, &[("Chapter-One", text)]);
    fs::create_dir_all(d.join("pictures")).unwrap();
    // 4 inches wide at 150 dots an inch, and one held on its side.
    fs::write(d.join("pictures/mill.png"), samples::png(600, 300)).unwrap();
    fs::write(d.join("pictures/turned.jpg"), samples::jpeg(300, 150, 6)).unwrap();
    d
}

fn bytes_of<'a>(files: &'a [(String, Vec<u8>)], name: &str) -> &'a [u8] {
    let found = files.iter().find(|(n, _)| n == name);
    &found.unwrap_or_else(|| panic!("{name} is missing")).1
}

fn made(out: &Exported, ext: &str) -> Vec<u8> {
    let named = |f: &&PathBuf| f.extension().is_some_and(|e| e == ext);
    fs::read(out.files.iter().find(named).unwrap()).unwrap()
}

/// The words of a scene without footnotes; only those may hold a picture in
/// the middle of a sentence.
fn scene(tag: &str, text: &str) -> String {
    match tag {
        "pictures-noted" => text.replace("In ![a](pictures/mill.png) line.\n", ""),
        _ => text.to_string(),
    }
}

#[test]
fn a_picture_reaches_every_format() {
    for (tag, text) in both() {
        let d = with_pictures(tag, &scene(tag, &text));
        let p = Project::load(&d).unwrap();
        let mut opts = all_options();
        opts.paperback = true;
        opts.paperback_pdf = false;
        let out = export(&p, &opts).unwrap();

        let word = |files: &[(String, Vec<u8>)], what: &str| {
            assert_eq!(
                bytes_of(files, "word/media/picture-1.png"),
                samples::png(600, 300),
                "{tag} {what}"
            );
            assert_eq!(
                bytes_of(files, "word/media/picture-2.jpg"),
                samples::jpeg(300, 150, 6),
                "{tag} {what}"
            );
            for part in [
                "word/document.xml",
                "word/_rels/document.xml.rels",
                "[Content_Types].xml",
                "word/styles.xml",
            ] {
                xml_doc(text_of(files, part)).unwrap_or_else(|e| panic!("{tag} {part}: {e}"));
            }
            let rels = text_of(files, "word/_rels/document.xml.rels");
            assert!(rels.contains("Target=\"media/picture-1.png\""), "{rels}");
            assert!(rels.contains("Target=\"media/picture-2.jpg\""), "{rels}");
            let kinds = text_of(files, "[Content_Types].xml");
            assert_eq!(kinds.matches("image/png").count(), 1, "{kinds}");
            assert_eq!(kinds.matches("image/jpeg").count(), 1, "{kinds}");
            let xml = text_of(files, "word/document.xml");
            // 600 dots at 150 an inch: 4 inches, 914400 units each.
            assert!(
                xml.contains("<wp:extent cx=\"3657600\" cy=\"1828800\"/>"),
                "{tag} {what}: {xml}"
            );
            // Held on its side: 1 by 2 inches, turned a quarter.
            assert!(
                xml.contains("<wp:extent cx=\"914400\" cy=\"1828800\"/>")
                    && xml.contains("rot=\"5400000\"")
                    && xml.contains("<a:ext cx=\"1828800\" cy=\"914400\"/>"),
                "{tag} {what}: {xml}"
            );
            let styles: Vec<_> = docx_paragraphs(xml);
            let at = styles.iter().position(|(s, _)| s == "Picture").unwrap();
            assert_eq!(
                styles[at + 1],
                ("Caption".into(), "The “old” mill".into()),
                "{tag} {what}"
            );
            assert_eq!(styles[at + 2].0, "Picture", "no words, no line for them");
            let sheet = text_of(files, "word/styles.xml");
            assert!(sheet.contains("w:styleId=\"Picture\"") && sheet.contains("\"Caption\""));
        };
        let docx: Vec<&PathBuf> = (out.files.iter())
            .filter(|f| f.extension().is_some_and(|e| e == "docx"))
            .collect();
        assert_eq!(docx.len(), 2, "the manuscript and the paperback");
        for path in docx {
            word(
                &unzip_bytes(&fs::read(path).unwrap()),
                &path.display().to_string(),
            );
        }

        let files = unzip_bytes(&made(&out, "epub"));
        assert_eq!(
            bytes_of(&files, "OEBPS/images/picture-1.png"),
            samples::png(600, 300)
        );
        let list = text_of(&files, "OEBPS/content.opf");
        assert!(
            list.contains("href=\"images/picture-1.png\"") && list.contains("image/jpeg"),
            "{list}"
        );
        let page = (files.iter())
            .filter(|(name, _)| name.ends_with(".xhtml"))
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
            .find(|page| page.contains("Before."))
            .unwrap();
        xml_doc(&page).unwrap();
        assert!(
            page.contains("alt=\"The “old” mill\"")
                && page.contains("<span class=\"caption\">The “old” mill</span>"),
            "{page}"
        );

        let md = String::from_utf8(made(&out, "md")).unwrap();
        assert!(md.contains("](../pictures/mill.png)"), "{md}");
        assert!(md.contains("![](../pictures/turned.jpg)"), "{md}");
        fs::remove_dir_all(&d).unwrap();
    }
}

#[test]
fn a_picture_that_is_gone_or_broken_stops_the_export() {
    let d = with_pictures("pictures-gone", PLAIN);
    fs::write(d.join("pictures/turned.jpg"), "not a picture").unwrap();
    let p = Project::load(&d).unwrap();
    let why = |p: &Project| format!("{:#}", export(p, &all_options()).unwrap_err());
    assert!(why(&p).contains("turned.jpg"), "{}", why(&p));
    assert!(why(&p).contains("Nothing was written"), "{}", why(&p));
    fs::remove_file(d.join("pictures/turned.jpg")).unwrap();
    assert!(why(&p).contains("turned.jpg"), "{}", why(&p));
    let there = d.join("exports");
    assert!(!there.exists() || fs::read_dir(&there).unwrap().next().is_none());
    fs::remove_dir_all(&d).unwrap();
}

/// A line in a box of code says how a picture is written. It isn't one.
#[test]
fn a_picture_in_a_box_of_code_is_only_words() {
    let noted = "\nNoted[^a].\n\n[^a]: A note.\n";
    for (tag, note) in [("pictures-code", ""), ("pictures-code-noted", noted)] {
        for fence in ["```", "~~~"] {
            let code = format!("{fence}\n![Gone](pictures/gone.png)\n{fence}");
            let text = format!("Before.\n\n{code}\n{note}");
            let d = flat_book(tag, &[("Chapter-One", text.as_str())]);
            let p = Project::load(&d).unwrap();
            let out = export(&p, &all_options()).unwrap_or_else(|e| panic!("{tag} {fence}: {e:#}"));
            let files = unzip_bytes(&made(&out, "docx"));
            let said = docx_paragraphs(text_of(&files, "word/document.xml"));
            assert!(
                said.iter()
                    .any(|(_, words)| words.contains("![Gone](pictures/gone.png)")),
                "{tag} {fence}: {said:?}"
            );
            let files = unzip_bytes(&made(&out, "epub"));
            assert!(
                files.iter().any(|(name, bytes)| {
                    name.ends_with(".xhtml")
                        && String::from_utf8_lossy(bytes).contains("![Gone](pictures/gone.png)")
                }),
                "{tag} {fence}"
            );
            let md = String::from_utf8(made(&out, "md")).unwrap();
            assert!(md.contains(&code), "{tag}: {md}");
            fs::remove_dir_all(&d).unwrap();
        }
    }
}

/// A paper has indented code too. Its examples need no file.
#[test]
fn a_picture_in_indented_code_of_a_paper_is_only_words() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    crate::project::Template::Essay
        .scaffold(root, Some("Tide"))
        .unwrap();
    let scene = root.join("manuscript/01-Introduction.md");
    fs::write(&scene, "Example:\n\n    ![Gone](pictures/gone.png)\n").unwrap();
    let paper = || {
        let p = Project::load(root).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();
        pictures_of(&p, &b, &all_options())
    };
    assert!(paper().is_ok());
    // One that is in the paper does.
    fs::write(&scene, "Words.\n\n![Gone](pictures/gone.png)\n").unwrap();
    assert!(paper().is_err());
}

/// What a box of code says stays as it was typed.
#[test]
fn no_sign_in_a_box_of_code_is_read_as_one() {
    let said = [
        "{.right} value",
        "{.center} ![Gone](pictures/gone.png)",
        "{.center} # Title",
        "# a comment",
        "> a prompt",
        "- an option",
        "1. a step",
        "{.center}",
        "***",
    ];
    for fence in ["```", "~~~"] {
        let text = format!(
            "Before.\n\n{fence}\n{}\n{fence}\n\n{{.right}} After.\n",
            said.join("\n")
        );
        let all: Vec<String> = (blocks(&text).iter())
            .map(|b| match b {
                Block::Para(words) => (*words).to_string(),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(&all[2..2 + said.len()], said, "{fence}");
        assert!(matches!(
            blocks(&text).last(),
            Some(Block::Set(Side::Right, "After."))
        ));
    }
}

/// A fence that never ends is a line like any other, so the picture under it
/// is still one.
#[test]
fn a_picture_under_a_fence_that_never_ends_is_shown() {
    let text = "Before.\n\n```\n\n![The mill](pictures/mill.png)\n";
    let d = with_pictures("pictures-open-fence", text);
    let p = Project::load(&d).unwrap();
    let out = export(&p, &all_options()).unwrap();
    let files = unzip_bytes(&made(&out, "docx"));
    assert_eq!(
        bytes_of(&files, "word/media/picture-1.png"),
        samples::png(600, 300)
    );
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_picture_under_an_open_fence_is_shown_beside_a_footnote_and_in_an_essay() {
    let open = "```text\n\n![Mill](pictures/mill.png)\n";
    let noted = format!("Noted[^a].\n\n[^a]: A note.\n\n{open}");
    let late = format!("{open}\nNoted[^a].\n\n[^a]: A note.\n");
    let mut hidden = Vec::new();
    for (essay, text) in [
        (false, &*noted),
        (false, &late),
        (true, open),
        (true, &noted),
    ] {
        let d = with_pictures("open-fence-noted", text);
        if essay {
            let settings = "template = 'essay'\nexport_profile = 'mla-9'\n[mla]\nname = 'Casey Lane'\n\
                 surname = 'Lane'\ninstructor = 'Professor Gray'\ncourse = 'Writing 201'\n\
                 date = '22 November 2026'\n";
            fs::remove_file(d.join("novel.toml")).unwrap();
            put(&d, "project.toml", settings);
        }
        let p = Project::load(&d).unwrap();
        assert_eq!(p.meta.uses_mla(), essay);
        let options = ExportOptions {
            epub: !essay,
            ..all_options()
        };
        let out = export(&p, &options).unwrap();
        for kind in ["docx", "epub"] {
            if essay && kind == "epub" {
                continue;
            }
            let files = unzip_bytes(&made(&out, kind));
            let mill = samples::png(600, 300);
            let text: String = (files.iter())
                .filter(|(name, _)| name.ends_with("ml"))
                .map(|(_, bytes)| String::from_utf8_lossy(bytes))
                .collect();
            let shown = text.contains("<img ") || text.contains("<a:blip ");
            // Each sign of the fence can be a run of its own.
            let words: String = (text.split('<'))
                .map(|tag| tag.split_once('>').map_or("", |(_, words)| words))
                .collect();
            if !shown
                || !words.contains("```text")
                || !files.iter().any(|(_, bytes)| *bytes == mill)
            {
                hidden.push((essay, kind, text));
            }
        }
        fs::remove_dir_all(&d).unwrap();
    }
    assert!(hidden.is_empty(), "{hidden:#?}");
}

#[test]
fn r5_text_markdown_shows_pictures_after_unfinished_fences() {
    use pulldown_cmark::{Event, Parser, Tag};
    for fence in ["```rust", "~~~"] {
        let text = format!("Before.\n\n{fence}\n\n![Mill](pictures/mill.png)\n");
        let d = with_pictures("r5-open-fence", &text);
        let p = Project::load(&d).unwrap();
        let out = export(&p, &all_options()).unwrap();
        let md = String::from_utf8(made(&out, "md")).unwrap();
        fs::remove_dir_all(&d).unwrap();
        assert!(Parser::new(&md).any(|event| matches!(
            event, Event::Start(Tag::Image { dest_url, .. }) if dest_url.as_ref() == "../pictures/mill.png"
        )), "{md}");
    }
}

#[test]
fn r5_text_markdown_shows_pictures_after_unfinished_fences_in_essays_and_front_matter() {
    use pulldown_cmark::{Event, Parser, Tag};
    let source = "```rust\n\n![Mill](pictures/mill.png)\n";
    let mut hidden = Vec::new();
    for template in ["essay", "novel"] {
        let d = with_pictures("r5-other-open-fence", "A lamp.");
        let mut settings = format!("template = '{template}'\n");
        if template == "essay" {
            settings.push_str("export_profile = 'mla-9'\n");
        }
        put(&d, "project.toml", &settings);
        let path = if template == "essay" {
            "manuscript/Chapter-One.md"
        } else {
            "front-matter/01-Title.md"
        };
        put(&d, path, source);
        let p = Project::load(&d).unwrap();
        assert_eq!(p.meta.uses_mla(), template == "essay");
        let out = export(
            &p,
            &ExportOptions {
                markdown: true,
                docx: false,
                epub: false,
                ..Default::default()
            },
        )
        .unwrap();
        let md = String::from_utf8(made(&out, "md")).unwrap();
        fs::remove_dir_all(&d).unwrap();
        if !Parser::new(&md).any(|event| matches!(
            event, Event::Start(Tag::Image { dest_url, .. }) if dest_url.as_ref() == "../pictures/mill.png"
        )) {
            hidden.push((template, md));
        }
    }
    assert!(hidden.is_empty(), "{hidden:#?}");
}

#[test]
fn r5_text_epub_flushes_the_paragraph_after_a_picture_and_before_a_note() {
    let text = "Before.\n\n![Mill](pictures/mill.png)\n\nAfter[^a].\n\n[^a]: Note.";
    let d = with_pictures("r5-picture-indent", text);
    let p = Project::load(&d).unwrap();
    let out = export(&p, &all_options()).unwrap();
    let files = unzip_bytes(&made(&out, "epub"));
    fs::remove_dir_all(&d).unwrap();
    let page = files
        .iter()
        .filter(|(name, _)| name.ends_with(".xhtml"))
        .map(|(_, bytes)| std::str::from_utf8(bytes).unwrap())
        .find(|page| page.contains("After"))
        .unwrap();
    assert!(page.contains("<p class=\"first\">After"), "{page}");
}

/// Word wants a number for each drawing that no other one in the file has.
#[test]
fn a_picture_that_is_shown_twice_has_two_numbers() {
    let text = "![One](pictures/mill.png)\n\nBetween.\n\n![Two](pictures/mill.png)\n";
    let d = with_pictures("pictures-twice", text);
    let p = Project::load(&d).unwrap();
    let mut opts = all_options();
    opts.paperback = true;
    opts.paperback_pdf = false;
    let out = export(&p, &opts).unwrap();
    let mut read = 0;
    for path in &out.files {
        if path.extension().is_none_or(|e| e != "docx") {
            continue;
        }
        let files = unzip_bytes(&fs::read(path).unwrap());
        let doc = xml_doc(text_of(&files, "word/document.xml")).unwrap();
        let numbers: Vec<&str> = doc
            .descendants()
            .filter(|n| n.tag_name().name() == "docPr")
            .filter_map(|n| n.attribute("id"))
            .collect();
        assert_eq!(numbers, ["1", "2"], "{}", path.display());
        // The picture itself is in the file once.
        let media = files.iter().filter(|(n, _)| n.starts_with("word/media/"));
        assert_eq!(media.count(), 1, "{}", path.display());
        read += 1;
    }
    assert_eq!(read, 2, "the manuscript and the paperback");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_picture_from_the_web_stays_as_it_was_typed() {
    let text = "Before.\n\n![A mill](https://example.invalid/mill.png)\n";
    let d = flat_book("pictures-web", &[("Chapter-One", text)]);
    let p = Project::load(&d).unwrap();
    let out = export(&p, &all_options()).unwrap();
    let files = unzip_bytes(&made(&out, "docx"));
    assert!(!files.iter().any(|(name, _)| name.contains("media/")));
    assert!(text_of(&files, "word/document.xml").contains("https://example.invalid/mill.png"));
    fs::remove_dir_all(&d).unwrap();
}

/// A picture in a paragraph is left out, with only a warning.
#[test]
fn the_paperbacks_pictures_stand_outside_a_paragraph() {
    let d = with_pictures("pictures-typst", PLAIN);
    let p = Project::load(&d).unwrap();
    let mut b = book(&p, None, Scope::Whole).unwrap();
    b.pictures = Pictures::of(&d, [PLAIN], None).unwrap();
    let print = crate::export_print::Print {
        layout: crate::export_print::Layout::from_meta(&p.meta.paperback),
        back: Vec::new(),
        meta: &p.meta.ebook,
    };
    let face = crate::export_print::Face {
        family: "Libertinus Serif".into(),
        small_caps: false,
    };
    let pages = crate::export_print::typeset(&b, &print, &face).unwrap();
    let how = pages.lines().find(|l| l.starts_with("#let sPicture("));
    let how = how.expect("how a picture is set");
    assert!(how.ends_with("; it })"), "{how}");
    assert!(pages.contains("#image("), "{pages}");
    fs::remove_dir_all(&d).unwrap();
}

#[test]
fn r7_text_only_picture_paragraphs_require_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let missing = "![Example](pictures/missing.png)";
    let joined = format!("Before \\\n{missing}");
    assert!(Pictures::of(dir.path(), [&*joined], None).is_ok());
    assert!(Pictures::of(dir.path(), [missing], None).is_err());
}

#[test]
fn r7_text_a_paperback_never_loses_a_caption_footnote() {
    let text = "![Mill[^n]](pictures/mill.png)\n\n[^n]: A source.\n";
    let d = with_pictures("pictures-caption-note", text);
    let p = Project::load(&d).unwrap();
    let b = book(&p, None, Scope::Whole).unwrap();
    let print = crate::export_print::Print {
        layout: crate::export_print::Layout::from_meta(&p.meta.paperback),
        back: Vec::new(),
        meta: &p.meta.ebook,
    };
    let face = crate::export_print::Face {
        family: "Libertinus Serif".into(),
        small_caps: false,
    };
    let result = crate::export_print::typeset(&b, &print, &face);
    fs::remove_dir_all(&d).unwrap();
    match result {
        Ok(printed) => {
            assert!(printed.contains("A source."), "{printed}");
            assert!(!printed.contains(['\u{e000}', '\u{e001}']), "{printed}");
        }
        Err(why) => assert!(why.to_string().contains("footnote"), "{why}"),
    }
}

#[test]
fn typst_prints_the_picture() {
    if !crate::pdf::has_typst() {
        return;
    }
    let d = with_pictures("pictures-pdf", PLAIN);
    let p = Project::load(&d).unwrap();
    let mut opts = all_options();
    opts.pdf = true;
    opts.paperback = true;
    opts.paperback_pdf = true;
    let out = export(&p, &opts).unwrap();
    assert!(out.pdf_error.is_none(), "{:?}", out.notes);
    let pdfs: Vec<Vec<u8>> = (out.files.iter())
        .filter(|f| f.extension().is_some_and(|e| e == "pdf"))
        .map(|f| fs::read(f).unwrap())
        .collect();
    for suffix in ["_Manuscript.pdf", "_Paperback.pdf"] {
        assert!(
            out.files
                .iter()
                .any(|path| path.is_file() && path.to_string_lossy().ends_with(suffix)),
            "{:?} {:?}",
            out.files,
            out.notes
        );
    }
    for pdf in pdfs {
        let shown = pdf.windows(14).filter(|w| w == b"/Subtype/Image");
        let spaced = pdf.windows(15).filter(|w| w == b"/Subtype /Image");
        assert!(shown.count() + spaced.count() >= 1, "no picture in the PDF");
    }
    fs::remove_dir_all(&d).unwrap();
}

/// A scene with a footnote is written by other code, which shows a picture in a
/// quotation. It has to be looked for there too.
#[test]
fn a_picture_in_a_quotation_is_shown_beside_a_footnote() {
    let text = "Before[^a].\n\n> ![Mill](pictures/mill.png)\n\nAfter.\n\n[^a]: Note.";
    let d = with_pictures("quoted-noted", text);
    let p = Project::load(&d).unwrap();
    let out = export(&p, &all_options()).unwrap();
    fs::remove_file(d.join("pictures/mill.png")).unwrap();
    let gone = export(&p, &all_options()).unwrap_err().to_string();
    let files = unzip_bytes(&made(&out, "docx"));
    bytes_of(&files, "word/media/picture-1.png");
    let files = unzip_bytes(&made(&out, "epub"));
    assert!(files.iter().any(|(name, _)| name.ends_with(".png")));
    fs::remove_dir_all(&d).unwrap();
    assert!(gone.contains("pictures/mill.png"), "{gone}");
}

/// Word and EPUB can't show a picture in a note, so they say so. A caption with
/// a note is no picture on the page, and goes out as it was typed.
#[test]
fn a_picture_in_a_note_is_refused_and_a_note_in_a_caption_stays() {
    for epub in [false, true] {
        let mut opts = all_options();
        (opts.docx, opts.pdf, opts.epub, opts.markdown) = (!epub, false, epub, false);
        let d = with_pictures(
            "noted-picture",
            "After[^a].\n\n[^a]: ![Mill](pictures/mill.png)",
        );
        let why = export(&Project::load(&d).unwrap(), &opts).unwrap_err();
        assert!(why.to_string().contains("image"), "{why}");
        assert!(!d.join("exports").exists());

        let d = with_pictures(
            "noted-caption",
            "![Mill[^a]](pictures/mill.png)\n\n[^a]: A source.",
        );
        let out = export(&Project::load(&d).unwrap(), &opts).unwrap();
        let files = unzip_bytes(&fs::read(&out.files[0]).unwrap());
        fs::remove_dir_all(&d).unwrap();
        let all: String = files
            .iter()
            .filter(|(name, _)| name.ends_with("ml"))
            .map(|(_, bytes)| std::str::from_utf8(bytes).unwrap())
            .collect();
        for words in ["Mill", "(pictures/mill.png)", "A source."] {
            assert!(all.contains(words), "{words}: {all}");
        }
    }
}

/// A backslash with spaces behind it is a word, also in a scene with a note.
#[test]
fn spaces_behind_a_backslash_end_the_paragraph_beside_a_footnote() {
    let d = flat_book(
        "noted-backslash",
        &[("Chapter-One", "Low\\  \ntide[^a].\n\n[^a]: Note.")],
    );
    let out = export(&Project::load(&d).unwrap(), &all_options()).unwrap();
    let files = unzip_bytes(&made(&out, "docx"));
    fs::remove_dir_all(&d).unwrap();
    let document = std::str::from_utf8(bytes_of(&files, "word/document.xml")).unwrap();
    assert!(!document.contains("<w:br/>"), "{document}");
    assert!(document.contains(">\\<"), "{document}");
}

/// The same at the end of a paragraph, where a backslash of its own says nothing.
#[test]
fn a_backslash_with_spaces_behind_it_stays_at_the_end_of_a_paragraph() {
    for (end, stays) in [("\\  ", true), ("\\\\", true), ("\\", false)] {
        let text = format!("Low{end}\n\nNext[^a].\n\n[^a]: Note.");
        let d = flat_book("noted-last-backslash", &[("Chapter-One", &text)]);
        let out = export(&Project::load(&d).unwrap(), &all_options()).unwrap();
        let files = unzip_bytes(&made(&out, "docx"));
        fs::remove_dir_all(&d).unwrap();
        let document = std::str::from_utf8(bytes_of(&files, "word/document.xml")).unwrap();
        assert_eq!(document.contains('\\'), stays, "{end:?}: {document}");
    }
}

/// In italics that go on over the line, a dot is one of the words.
#[test]
fn a_dot_inside_italics_is_no_item_in_an_epub_with_footnotes() {
    for (text, item) in [
        ("*First line\n• Second* line[^a].\n\n[^a]: Note.", false),
        ("First line\n• Second line[^a].\n\n[^a]: Note.", true),
    ] {
        let d = flat_book("dot-in-italics-epub", &[("Chapter-One", text)]);
        let out = export(&Project::load(&d).unwrap(), &all_options()).unwrap();
        let files = unzip_bytes(&made(&out, "epub"));
        fs::remove_dir_all(&d).unwrap();
        let pages = files.iter().filter(|(name, _)| name.ends_with(".xhtml"));
        let mut pages = pages.map(|(_, b)| std::str::from_utf8(b).unwrap());
        let page = pages.find(|page| page.contains("Second")).unwrap();
        assert_eq!(page.contains("<p class=\"item\">"), item, "{page}");
        assert_eq!(page.contains("<em>• Second</em>"), !item, "{page}");
    }
}
