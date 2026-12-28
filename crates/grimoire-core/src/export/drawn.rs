//! The pictures of an export, read once, and how each format says one.
use super::*;
use crate::pictures::{self, Picture};
use std::sync::Arc;

/// All the pictures of one export may take this much memory.
const MAX_ALL: usize = 200 * 1024 * 1024;

/// Every picture the export needs, by the name its scenes use.
#[derive(Debug, Clone, Default)]
pub struct Pictures {
    all: Arc<Vec<(String, Picture)>>,
    /// How the words under one are set. None: as they're typed.
    hyphen: Option<typeset::SpacedHyphen>,
}

impl Pictures {
    /// Read the pictures these texts name. One that isn't there stops the
    /// export: a book that silently lost a picture would be worse.
    pub(crate) fn of<'t>(
        root: &Path,
        texts: impl IntoIterator<Item = &'t str>,
        hyphen: Option<typeset::SpacedHyphen>,
    ) -> Result<Pictures> {
        let mut all: Vec<(String, Picture)> = Vec::new();
        let mut size = 0;
        for text in texts {
            if !text.contains("![") {
                continue;
            }
            for (line, code) in footnote_source::code_lines(text, false) {
                if code || !line.contains("![") {
                    continue;
                }
                let Some(found) = pictures::alone(Side::of(line).1) else {
                    continue;
                };
                if all.iter().any(|(file, _)| file == found.file) {
                    continue;
                }
                let picture = pictures::open(root, found.file).map_err(|why| {
                    anyhow::anyhow!(
                        "{why:#}. Put it back, or take it out of the text. Nothing was written"
                    )
                })?;
                size += picture.bytes.len();
                if size > MAX_ALL {
                    bail!("the pictures are over 200 MB together. Use smaller copies of them");
                }
                all.push((found.file.to_string(), picture));
            }
        }
        Ok(Pictures {
            all: Arc::new(all),
            hyphen,
        })
    }

    pub(crate) fn find(&self, file: &str) -> Option<Shown<'_>> {
        let at = self.all.iter().position(|(name, _)| name == file)?;
        Some(Shown {
            number: at + 1,
            picture: &self.all[at].1,
        })
    }

    /// The words under one, with the book's quotes and dashes.
    pub(crate) fn words<'t>(&self, words: &'t str) -> Cow<'t, str> {
        match self.hyphen {
            Some(hyphen) => typeset::line(words.trim(), hyphen),
            None => Cow::Borrowed(words.trim()),
        }
    }

    fn numbered(&self) -> impl Iterator<Item = Shown<'_>> {
        self.all.iter().enumerate().map(|(i, (_, picture))| Shown {
            number: i + 1,
            picture,
        })
    }

    /// Put the ones `document` names beside it, for Typst to find.
    pub(crate) fn put_beside(&self, document: &str, dir: &Path) -> Result<()> {
        for shown in self.numbered() {
            if document.contains(&shown.name()) {
                std::fs::write(dir.join(shown.name()), &shown.picture.bytes)?;
            }
        }
        Ok(())
    }

    /// The parts of a Word file, with the pictures its pages name.
    pub(crate) fn word_parts(&self, parts: Vec<(String, String)>) -> Vec<(String, Vec<u8>)> {
        let used: Vec<Shown> = {
            let document = parts.iter().find(|(name, _)| name == "word/document.xml");
            self.numbered()
                .filter(|s| document.is_some_and(|(_, xml)| xml.contains(&s.embed())))
                .collect()
        };
        let mut out: Vec<(String, Vec<u8>)> = parts
            .into_iter()
            .map(|(name, mut xml)| {
                if used.is_empty() {
                    return (name, xml.into_bytes());
                }
                if name == "[Content_Types].xml" {
                    let kinds = "<Default Extension=\"png\" ContentType=\"image/png\"/>\
                                 <Default Extension=\"jpg\" ContentType=\"image/jpeg\"/><Override";
                    xml = xml.replacen("<Override", kinds, 1);
                } else if name == "word/_rels/document.xml.rels" {
                    let mut more = String::new();
                    for s in &used {
                        let _ = write!(
                            more,
                            "<Relationship Id=\"{}\" Type=\"{R_NS}/image\" Target=\"media/{}\"/>",
                            s.id(),
                            s.name()
                        );
                    }
                    more.push_str("</Relationships>");
                    xml = xml.replace("</Relationships>", &more);
                }
                (name, xml.into_bytes())
            })
            .collect();
        for s in used {
            out.push((format!("word/media/{}", s.name()), s.picture.bytes.clone()));
        }
        out
    }

    /// The pictures these pages of an ebook show: their places in the package,
    /// what they are, and their bytes.
    pub(crate) fn in_pages<'p>(
        &'p self,
        pages: impl Iterator<Item = &'p str> + Clone,
    ) -> Vec<(String, &'static str, &'p [u8])> {
        self.numbered()
            .filter(|s| pages.clone().any(|page| page.contains(&s.source())))
            .map(|s| {
                let bytes = s.picture.bytes.as_slice();
                (s.href(), s.picture.facts.kind.media(), bytes)
            })
            .collect()
    }

    /// A picture in an ebook, inside its paragraph. Its words are under it, and
    /// say what it is to somebody who can't see it.
    pub(crate) fn html(&self, found: pictures::Alone) -> Option<String> {
        let shown = self.find(found.file)?;
        let words = xml_escape(&self.words(found.words));
        let mut out = format!(
            "<img class=\"picture\" {} alt=\"{words}\"/>",
            shown.source()
        );
        if !words.is_empty() {
            let _ = write!(out, "<span class=\"caption\">{words}</span>");
        }
        Some(out)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Shown<'a> {
    number: usize,
    pub picture: &'a Picture,
}

impl Shown<'_> {
    /// Its name beside a Typst file, and in a package.
    pub fn name(&self) -> String {
        format!("picture-{}.{}", self.number, self.picture.facts.kind.ext())
    }

    fn href(&self) -> String {
        format!("images/{}", self.name())
    }

    fn source(&self) -> String {
        format!("src=\"{}\"", self.href())
    }

    fn id(&self) -> String {
        format!("rIdPicture{}", self.number)
    }

    fn embed(&self) -> String {
        format!("r:embed=\"{}\"", self.id())
    }

    /// The picture as a run of a Word paragraph, `width` by `height` points.
    pub fn word(&self, words: &str, (width, height): (f64, f64), drawings: &mut usize) -> String {
        let emu = |points: f64| (points * 12_700.0).round() as i64;
        let (w, h) = (emu(width), emu(height));
        // Word turns nothing by itself, so it is told what the camera said. Its
        // sizes are from before the turn.
        let turn = self.picture.facts.turn;
        let (inner_w, inner_h) = if turn % 2 == 1 { (h, w) } else { (w, h) };
        let rot = if turn == 0 {
            String::new()
        } else {
            format!(" rot=\"{}\"", u32::from(turn) * 5_400_000)
        };
        // A drawing has its own ID even when two runs share one media part.
        *drawings += 1;
        let n = *drawings;
        let words = xml_escape(words);
        format!(
            "<w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\" \
             xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\">\
             <wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:docPr id=\"{n}\" name=\"Picture {n}\" descr=\"{words}\"/>\
             <a:graphic xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\
             <a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
             <pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
             <pic:nvPicPr><pic:cNvPr id=\"{n}\" name=\"{}\"/><pic:cNvPicPr/></pic:nvPicPr>\
             <pic:blipFill><a:blip xmlns:r=\"{R_NS}\" {}/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
             <pic:spPr><a:xfrm{rot}><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{inner_w}\" cy=\"{inner_h}\"/></a:xfrm>\
             <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>\
             </a:graphicData></a:graphic></wp:inline></w:drawing></w:r>",
            self.name(),
            self.embed(),
        )
    }

    /// The picture in Typst, which turns it by itself.
    pub fn typst(&self, (width, height): (f64, f64)) -> String {
        format!(
            "#image({}, width: {width:.2}pt, height: {height:.2}pt)",
            typst_string(&self.name())
        )
    }
}

/// What a drawing in a Word run looks like in Typst.
pub(super) fn typst_of(drawing: roxmltree::Node) -> Option<String> {
    let named = |name: &str| {
        let mut all = drawing.descendants();
        all.find(|n| n.tag_name().name() == name)
    };
    let size = |side: &str| {
        let of = named("extent")?.attribute(side)?;
        Some(of.parse::<f64>().ok()? / 12_700.0)
    };
    let name = named("cNvPr")?.attribute("name")?;
    Some(format!(
        "#image({}, width: {:.2}pt, height: {:.2}pt)",
        typst_string(name),
        size("cx")?,
        size("cy")?
    ))
}

impl Look {
    /// The room for a picture between the margins, in points. It never takes
    /// the whole page: its words, and some of the story, stand there too.
    pub(super) fn picture_room(&self) -> (f64, f64) {
        let pt = |twips: u32| f64::from(twips) / 20.0;
        (
            pt(self.text_width()),
            pt(self.height - 2 * self.margin) * 0.7,
        )
    }
}

/// A picture and the words under it, as paragraphs of the manuscript.
pub(super) fn word_paras(
    drawings: &mut usize,
    pictures: &Pictures,
    found: pictures::Alone,
    look: &Look,
) -> Option<Vec<Para>> {
    let shown = pictures.find(found.file)?;
    let (width, height) = look.picture_room();
    let words = pictures.words(found.words);
    let size = shown.picture.fit(width, height);
    let mut out = vec![Para::new("Picture", shown.word(&words, size, drawings))];
    if !words.is_empty() {
        out.push(Para::new("Caption", docx_text(&look.text(&words))));
    }
    Some(out)
}
