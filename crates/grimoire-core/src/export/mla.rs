//! Prepare the same public Markdown and MLA citation runs for Word and PDF.

use super::footnote_source::{Lists, Sign, markdown_beside_pictures as beside_the_pictures};
use anyhow::{Context, Result, ensure};
use hayagriva::Formatted;
use hayagriva::citationberg::{FontStyle, FontWeight};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::collections::HashMap;

use super::*;
use crate::citations::{self, Cite};
use crate::preflight::{PreflightIssue, PreflightSeverity};
use crate::sources;

const MARK: &str = "\u{e000}";

struct Paragraph {
    style: &'static str,
    items: Vec<Inline>,
}

enum Inline {
    Text(String, bool, bool),
    Citation(usize),
    Footnote(Vec<Paragraph>),
    /// The line it was typed on.
    Picture(String),
    Break,
}

struct Paper<'a> {
    details: &'a crate::project::MlaDetails,
    title: &'a str,
    paragraphs: Vec<Paragraph>,
    citations: citations::mla::PaperCitations,
    pictures: Pictures,
}

pub(super) fn issues(p: &Project, b: &Book, options: &ExportOptions) -> Vec<PreflightIssue> {
    let mla = p.meta.uses_mla();
    let rich = options.docx || options.pdf || options.epub || options.paperback;
    let requirement = |message: String| PreflightIssue {
        severity: PreflightSeverity::Error,
        category: "MLA 9".into(),
        scene_id: None,
        scene_title: None,
        line: None,
        message,
    };
    let mut issues = Vec::new();
    if mla && rich {
        if options.epub || options.paperback {
            issues.push(requirement(
                "MLA 9 papers export to Word, PDF or Markdown.".into(),
            ));
        }
        for (label, value) in p.meta.mla.fields() {
            if value.trim().is_empty() {
                issues.push(requirement(format!(
                    "Enter {label} in MLA 9 paper details."
                )));
            }
        }
        if b.title.trim().is_empty() {
            issues.push(requirement("Enter a project title.".into()));
        }
    }
    let mut source_file = None;
    let mut checked_pending = false;
    for &i in &b.source_indices {
        let n = &p.nodes[i];
        if mla
            && rich
            && p.nodes.iter().any(|copy| {
                copy.path.parent() == n.path.parent()
                    && copy.copy_of.as_ref().is_some_and(|origin| {
                        n.path
                            .file_stem()
                            .is_some_and(|stem| stem == origin.original.as_str())
                    })
            })
        {
            let mut issue =
                requirement("Settle the manuscript's pending changes before export.".into());
            issue.scene_id = Some(i);
            issue.scene_title = Some(
                n.path
                    .strip_prefix(&p.root)
                    .unwrap_or(&n.path)
                    .display()
                    .to_string(),
            );
            issues.push(issue);
        }
        let kept = notes::note_ranges(&n.body);
        for marker in citations::markers(&notes::covered(&n.body)) {
            if kept
                .iter()
                .any(|&(a, z)| marker.range.start < z && a < marker.range.end)
            {
                continue;
            }
            let mut issue = PreflightIssue {
                severity: if rich {
                    PreflightSeverity::Error
                } else {
                    PreflightSeverity::Warning
                },
                category: "Citations".into(),
                scene_id: Some(i),
                scene_title: Some(
                    n.path
                        .strip_prefix(&p.root)
                        .unwrap_or(&n.path)
                        .display()
                        .to_string(),
                ),
                line: Some(
                    1 + n.body[..marker.range.start]
                        .bytes()
                        .filter(|&c| c == b'\n')
                        .count(),
                ),
                message: String::new(),
            };
            if rich && !checked_pending {
                checked_pending = true;
                match sources::parked_sources(&p.root) {
                    Ok(pending) if !pending.is_empty() => issues.push(requirement(
                        "Settle the Drive conflict in project sources before formatting citations."
                            .into(),
                    )),
                    Err(e) => issues.push(requirement(format!(
                        "Could not check project source conflicts: {e}"
                    ))),
                    _ => (),
                }
            }
            if rich && !mla {
                issue.message = "Select the MLA 9 paper layout to format citations.".into();
            } else if let Err(reason) = marker.items {
                issue.message = format!("{reason}.");
            } else if let Ok(items) = marker.items {
                let sources = source_file.get_or_insert_with(|| sources::Snapshot::open(&p.root));
                match sources {
                    Ok(s) => {
                        let missing = items
                            .iter()
                            .filter(|c| s.sources.get(c.key).is_none())
                            .map(|c| c.key)
                            .collect::<Vec<_>>();
                        if !missing.is_empty() {
                            issue.message =
                                format!("Add project sources for {}.", missing.join(", "));
                        }
                    }
                    Err(e) => issue.message = format!("{e:#}"),
                }
            }
            if !issue.message.is_empty() {
                issues.push(issue);
            }
            if issues.len() >= 512 {
                return issues;
            }
        }
    }
    issues
}

pub(super) fn validate(p: &Project, b: &Book) -> Result<()> {
    prepare(p, b).map(|_| ())
}

fn prepare<'a>(p: &'a Project, b: &Book) -> Result<Paper<'a>> {
    let mut paragraphs = Vec::new();
    let prepared: Vec<_> = b
        .source_indices
        .iter()
        .map(|&i| citations::PreparedCitations::from_raw(&p.nodes[i].body))
        .collect();
    let mark = (1..)
        .map(|n| MARK.repeat(n))
        .find(|mark| {
            prepared
                .iter()
                .all(|scene| !scene.public_text.contains(mark))
        })
        .context("Could not reserve citation positions")?;
    let mut ordered = Vec::new();
    for (&id, scene_prepared) in b.source_indices.iter().zip(&prepared) {
        let text = scene_prepared.public_text.as_str();
        let mut saved = Vec::new();
        let mut masked = String::new();
        let mut start = 0;
        for cite in scene_prepared.markers() {
            let items = cite.items.map_err(|e| anyhow::anyhow!("{e}"))?;
            masked.push_str(&text[start..cite.range.start]);
            write!(masked, "{mark}{}{mark}", saved.len())?;
            saved.push(items);
            start = cite.range.end;
        }
        masked.push_str(&text[start..]);
        let scene = footnote_source::with_scene(&masked, |events, definitions| {
            parse(events, definitions, &mark, &saved, &mut ordered, false)
        })
        .and_then(|parsed| match parsed {
            Some(paragraphs) => Ok(paragraphs),
            None => {
                let words = footnote_source::literal_unclosed_fences(&masked);
                let numbered = footnote_source::markdown_lists(&words);
                let events = Parser::new_ext(&numbered, Options::ENABLE_TABLES);
                let events = footnote_source::with_turns(events);
                parse(&events, &HashMap::new(), &mark, &saved, &mut ordered, false)
            }
        })
        .with_context(|| format!("Preparing {}", p.nodes[id].path.display()))?;
        paragraphs.extend(scene);
    }
    // MLA numbers its figures through the whole paper.
    let captions = paragraphs.iter_mut().filter(|p| p.style == "Caption");
    for (i, caption) in captions.enumerate() {
        let number = format!("Fig. {}. ", i + 1);
        caption.items.insert(0, Inline::Text(number, false, false));
    }
    let sources = if ordered.is_empty() {
        sources::Sources::default()
    } else {
        sources::Snapshot::open(&p.root)?.sources
    };
    let citations = citations::mla::render(&sources, &ordered)?;
    Ok(Paper {
        details: &p.meta.mla,
        title: &p.meta.title,
        paragraphs,
        citations,
        pictures: b.pictures.clone(),
    })
}

fn parse<'a>(
    events: &[Event<'_>],
    notes: &HashMap<String, Vec<Event<'_>>>,
    mark: &str,
    saved: &[Vec<Cite<'a>>],
    ordered: &mut Vec<Vec<Cite<'a>>>,
    in_note: bool,
) -> Result<Vec<Paragraph>> {
    let mut out = Vec::new();
    let mut style = if in_note { "FootnoteText" } else { "Normal" };
    let mut items = Vec::new();
    let mut italic = 0usize;
    let mut bold = 0usize;
    let mut quote = 0usize;
    let mut code = false;
    let mut links = Vec::new();
    let mut lists = Lists::default();
    // What stands before the words of this paragraph.
    let mut sign: Option<Sign> = None;
    let mut typed = String::new();
    let flush =
        |items: &mut Vec<Inline>, out: &mut Vec<Paragraph>, style, sign: &mut Option<Sign>| {
            let sign = sign.take().unwrap_or_default();
            if items.is_empty() {
                return;
            }
            let mut items = std::mem::take(items);
            let style = match sign.side {
                Side::Left if sign.mark.is_some() && style == "Normal" => "ListItem",
                Side::Centre | Side::Right if !in_note => docx_side(sign.side),
                _ => style,
            };
            let mark = sign.mark.map(|mark| {
                let after = if style == "ListItem" { "\t" } else { " " };
                Inline::Text(format!("{mark}{after}"), false, false)
            });
            items.splice(0..0, mark);
            out.push(Paragraph { style, items });
        };
    let mut skip = 0;
    for (i, event) in events.iter().enumerate() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if !typed.is_empty()
            && matches!(
                event,
                Event::Code(_)
                    | Event::FootnoteReference(_)
                    | Event::End(TagEnd::Link)
                    | Event::HardBreak
            )
        {
            items.push(Inline::Text(std::mem::take(&mut typed), false, false));
        }
        match event {
            Event::Start(Tag::Image { .. })
                if !in_note
                    && let Some((line, more)) = super::footnote_source::picture_at(events, i) =>
            {
                flush(&mut items, &mut out, style, &mut sign);
                let words = alone(&line).map_or("", |found| found.words).to_string();
                out.push(Paragraph {
                    style: "Picture",
                    items: vec![Inline::Picture(line)],
                });
                let said = (!words.is_empty()).then_some(Inline::Text(words, false, false));
                out.push(Paragraph {
                    style: "Caption",
                    items: said.into_iter().collect(),
                });
                skip = more;
            }
            Event::Start(Tag::Paragraph) => (),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::CodeBlock) => {
                code = false;
                flush(&mut items, &mut out, style, &mut sign);
                style = if in_note {
                    "FootnoteText"
                } else if quote > 0 {
                    "Quote"
                } else {
                    "Normal"
                };
            }
            Event::Start(Tag::Heading { .. }) => {
                if !in_note {
                    style = "Centered";
                }
            }
            Event::Start(Tag::CodeBlock(_)) => {
                code = true;
                if !in_note {
                    style = "Unindented";
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                quote += 1;
                if !in_note {
                    style = "Quote";
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                quote -= 1;
                if quote == 0 && !in_note {
                    style = "Normal";
                }
            }
            Event::Start(Tag::Emphasis) => italic += 1,
            Event::End(TagEnd::Emphasis) => italic -= 1,
            Event::Start(Tag::Strong) => bold += 1,
            Event::End(TagEnd::Strong) => bold -= 1,
            Event::Start(Tag::Link { dest_url, .. }) => links.push(dest_url),
            Event::End(TagEnd::Link) => {
                if let Some(url) = links.pop() {
                    items.push(Inline::Text(format!(" ({url})"), false, false));
                }
            }
            Event::Start(Tag::List(start)) if !in_note => {
                flush(&mut items, &mut out, style, &mut sign);
                lists.open(*start);
            }
            Event::End(TagEnd::List(_)) => lists.close(),
            Event::Start(Tag::Item) => (sign, typed) = lists.next(),
            Event::End(TagEnd::Item) => {
                flush(&mut items, &mut out, style, &mut sign);
                typed.clear();
            }
            Event::Text(text) => {
                let mut text = format!("{}{text}", std::mem::take(&mut typed));
                if !code
                    && items.is_empty()
                    && sign.is_none()
                    // In italics, bold or a link it's a word.
                    && italic == 0 && bold == 0 && links.is_empty()
                    && matches!(style, "Normal" | "Quote" | "FootnoteText")
                    && let Some((found, words)) = Sign::take(&text)
                {
                    sign = Some(found);
                    text = words.to_string();
                }
                let mut parts = text.split(mark);
                while let Some(text) = parts.next() {
                    if !text.is_empty() {
                        items.push(Inline::Text(text.to_owned(), italic != 0, bold != 0));
                    }
                    if let Some(id) = parts.next() {
                        let id: usize = id
                            .parse()
                            .context("Incomplete citation marker during layout")?;
                        let group = saved
                            .get(id)
                            .context("Unknown citation marker during layout")?;
                        items.push(Inline::Citation(ordered.len()));
                        ordered.push(group.clone());
                    }
                }
            }
            Event::Code(text) => items.push(Inline::Text(text.to_string(), false, false)),
            // A line is a paragraph, as on the page and in every other export.
            Event::SoftBreak if !in_note => flush(&mut items, &mut out, style, &mut sign),
            Event::SoftBreak => items.push(Inline::Text(" ".into(), false, false)),
            Event::HardBreak => items.push(Inline::Break),
            Event::Rule => flush(&mut items, &mut out, style, &mut sign),
            Event::FootnoteReference(label) => {
                ensure!(!in_note, "Nested footnote references cannot be exported.");
                let definition = notes
                    .get(&crate::footnotes::normalize(label))
                    .context("Missing footnote definition")?;
                let content = parse(definition, notes, mark, saved, ordered, true)?;
                ensure!(!content.is_empty(), "A footnote needs text.");
                items.push(Inline::Footnote(content));
            }
            _ => bail!(
                "This Markdown structure cannot be laid out in MLA yet. Use Markdown to preserve it."
            ),
        }
    }
    flush(&mut items, &mut out, style, &mut sign);
    Ok(out)
}

pub(super) fn export(p: &Project, b: &Book, opts: &ExportOptions) -> Result<Exported> {
    let findings = issues(p, b, opts);
    if findings
        .iter()
        .any(|i| i.severity == PreflightSeverity::Error)
    {
        bail!(
            "{}",
            findings
                .iter()
                .map(|i| format!(
                    "{}{}",
                    i.scene_title
                        .as_ref()
                        .zip(i.line)
                        .map_or(String::new(), |(file, line)| format!("{file}:{line}: ")),
                    i.message
                ))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    let paper = if opts.docx || opts.pdf {
        Some(prepare(p, b)?)
    } else {
        None
    };
    let word = paper.as_ref().map(Paper::word).transpose()?;
    let dir = p.root.join("exports");
    std::fs::create_dir_all(&dir)?;
    let stem = format!(
        "{}_{}_MLA",
        crate::names::stem(&p.meta.mla.surname),
        crate::names::stem(&b.title)
    );
    let mut files = Vec::new();
    let mut kept = Vec::new();
    let mut pdf_error = None;
    let mut mla_document = None;
    if let Some((bytes, _)) = &word {
        let docx = dir.join(format!("{stem}.docx"));
        kept.extend(crate::made::put(&p.root, &docx, bytes)?);
        files.push(docx.clone());
        if let Some(paper) = paper.as_ref().filter(|_| opts.pdf) {
            let path = docx.with_extension("pdf");
            kept.extend(crate::made::step_aside(&p.root, &path)?);
            match crate::pdf::typst(&paper.typst(), &b.pictures, &path) {
                Ok(aside) => {
                    kept.extend(aside);
                    files.push(path);
                }
                Err(e) => {
                    pdf_error = Some(if path.is_file() {
                        format!("{e:#}. The existing PDF is from an earlier export.")
                    } else {
                        format!("{e:#}")
                    });
                }
            }
        }
    }
    if !opts.pdf
        && let (Some(paper), Some(path)) = (&paper, files.first())
    {
        mla_document = Some((paper.typst(), path.with_extension("pdf")));
    }
    if opts.markdown {
        let path = dir.join(format!("{}.md", slug(&b.title)));
        let mut labels = footnote_source::Labels::default();
        let raw = b
            .source_indices
            .iter()
            .map(|&i| labels.scene(beside_the_pictures(&notes::strip_notes(&p.nodes[i].body))))
            .collect::<Vec<_>>()
            .join("\n\n");
        kept.extend(crate::made::put(&p.root, &path, raw.as_bytes())?);
        files.push(path);
    }
    Ok(Exported {
        files,
        words: b.words,
        chapters: b.chapters,
        pages: pages(b),
        tks: b.tks.clone(),
        empty: b.empty,
        kept,
        pdf_error,
        notes: findings.into_iter().map(|i| i.message).collect(),
        manuscript_footnotes: word.map_or(0, |(_, n)| n),
        paperback_document: None,
        mla_document,
        manuscript_typst: None,
        paperback_typst: None,
        pictures: b.pictures.clone(),
    })
}

impl Paper<'_> {
    fn word(&self) -> Result<(Vec<u8>, usize)> {
        let look = Look::of(&Manuscript::default());
        let mut paragraphs = self
            .details
            .fields()
            .into_iter()
            .enumerate()
            .filter(|(i, _)| *i != 1)
            .map(|(_, (_, value))| Para::new("Unindented", docx_text(value.trim())))
            .collect::<Vec<_>>();
        paragraphs.push(Para::new("Centered", docx_text(self.title)));
        let mut footnotes = docx_footnotes::Footnotes::with(&self.pictures);
        for p in &self.paragraphs {
            paragraphs.push(self.word_para(p, &mut footnotes)?);
        }
        if !self.citations.works_cited.is_empty() {
            let mut heading = Para::new("Centered", docx_text("Works Cited"));
            heading.page_break = true;
            paragraphs.push(heading);
            for item in &self.citations.works_cited {
                paragraphs.push(Para::new(
                    "MlaWorksCited",
                    item.iter().map(word_citation).collect(),
                ));
            }
        }
        let mut doc =
            format!("{XML_HEAD}<w:document xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"><w:body>\n");
        for para in paragraphs {
            doc.push_str(&para.xml(None, 480));
        }
        write!(
            doc,
            "<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rIdHeader\"/>{}<w:pgNumType w:start=\"1\"/></w:sectPr></w:body></w:document>",
            look.page()
        )?;
        let header = page_header(&format!("{} ", self.details.surname.trim()));
        docx_package(
            self.title,
            self.details.name.trim(),
            doc,
            header,
            &look,
            footnotes,
            true,
        )
    }

    fn word_para(&self, p: &Paragraph, notes: &mut docx_footnotes::Footnotes) -> Result<Para> {
        let mut runs = String::new();
        for item in &p.items {
            match item {
                Inline::Text(text, italic, bold) => runs.push_str(&word_text(text, *italic, *bold)),
                Inline::Citation(i) => {
                    runs.extend(self.citations.citations[*i].iter().map(word_citation))
                }
                Inline::Break => runs.push_str("<w:r><w:br/></w:r>"),
                Inline::Picture(line) => {
                    if let Some((shown, words, size)) = self.shown(line) {
                        runs.push_str(&shown.word(words, size, &mut notes.drawings));
                    }
                }
                Inline::Footnote(contents) => {
                    let paragraphs = contents
                        .iter()
                        .map(|p| self.word_para(p, notes))
                        .collect::<Result<Vec<_>>>()?;
                    runs.push_str(&notes.add(paragraphs)?);
                }
            }
        }
        Ok(Para::new(p.style, runs))
    }

    /// A picture, its words, and its size on the paper.
    fn shown<'s>(&'s self, line: &'s str) -> Option<(drawn::Shown<'s>, &'s str, (f64, f64))> {
        let found = alone(line)?;
        let shown = self.pictures.find(found.file)?;
        let (width, height) = Look::of(&Manuscript::default()).picture_room();
        Some((shown, found.words, shown.picture.fit(width, height)))
    }

    fn typst(&self) -> String {
        let surname = typst_string(self.details.surname.trim());
        let mut s = format!(
            r#"#set text(font:"Liberation Serif", size:12pt, top-edge:0.8em, bottom-edge:-0.2em)
#set page("us-letter", margin:1in, header-ascent:0pt, header:align(top + right, pad(top:0.5in, context [#text({surname}) #counter(page).display("1")])))
#set par(leading:1em, spacing:1em)
#show footnote.entry: set text(size:12pt)
#show footnote.entry: set par(leading:1em, spacing:1em)
"#
        );
        s.push_str(noted::HELPERS);
        for (i, (_, value)) in self.details.fields().into_iter().enumerate() {
            if i != 1 {
                s.push_str(&format!(
                    "#text({}) #linebreak()\n",
                    typst_string(value.trim())
                ));
            }
        }
        s.push_str(&format!(
            "#align(center)[#text({})]\n\n",
            typst_string(self.title)
        ));
        for p in &self.paragraphs {
            self.typst_paragraph(p, &mut s);
        }
        if !self.citations.works_cited.is_empty() {
            s.push_str("#pagebreak()\n#align(center)[Works Cited]\n\n");
            for item in &self.citations.works_cited {
                s.push_str("#par(hanging-indent:0.5in)[");
                for run in item {
                    typst_run(&mut s, &run.text, italic(run), bold(run));
                }
                s.push_str("]\n\n");
            }
        }
        s
    }

    fn typst_paragraph(&self, p: &Paragraph, out: &mut String) {
        let noted = (p.items.iter()).any(|item| matches!(item, Inline::Footnote(_)));
        if noted {
            out.push_str("#alone[");
        }
        out.push_str(match p.style {
            "Normal" => "#par(first-line-indent:(amount:0.5in, all:true))[",
            "Centered" | "Caption" => "#align(center)[#par[",
            // It stays on the page of its words.
            "Picture" => "#block(sticky:true, width:100%)[#align(center)[",
            "RightAligned" => "#align(right)[#par[",
            // Set in by its lines: a block could leave a note on another page.
            "ListItem" => {
                "#par(first-line-indent:(amount:0.5in, all:true), hanging-indent:0.75in)["
            }
            "Quote" => "#par(first-line-indent:(amount:0.5in, all:true), hanging-indent:0.5in)[",
            _ => "#par[",
        });
        let mut items = &p.items[..];
        if p.style == "ListItem"
            && let Some((Inline::Text(mark, ..), words)) = items.split_first()
        {
            // The words line up after it.
            out.push_str("#box(width:0.25in)[");
            typst_run(out, mark.trim_end(), false, false);
            out.push(']');
            items = words;
        }
        self.typst_items(items, out);
        if matches!(p.style, "Centered" | "Caption" | "Picture" | "RightAligned") {
            out.push(']');
        }
        if noted {
            out.push(']');
        }
        out.push_str("]\n\n");
    }

    fn typst_items(&self, items: &[Inline], out: &mut String) {
        for item in items {
            match item {
                Inline::Text(text, italic, bold) => typst_run(out, text, *italic, *bold),
                Inline::Citation(i) => {
                    for run in &self.citations.citations[*i] {
                        typst_run(out, &run.text, italic(run), bold(run));
                    }
                }
                Inline::Break => out.push_str("#linebreak()"),
                Inline::Picture(line) => {
                    if let Some((shown, _, size)) = self.shown(line) {
                        out.push_str(&shown.typst(size));
                    }
                }
                Inline::Footnote(note) => {
                    out.push_str("#footnote[");
                    for (i, p) in note.iter().enumerate() {
                        if i > 0 {
                            out.push_str("#parbreak()");
                        }
                        self.typst_items(&p.items, out);
                    }
                    out.push(']');
                }
            }
        }
    }
}

fn italic(run: &Formatted) -> bool {
    run.formatting.font_style != FontStyle::Normal
}
fn bold(run: &Formatted) -> bool {
    matches!(run.formatting.font_weight, FontWeight::Bold)
}

fn word_citation(run: &Formatted) -> String {
    word_text(&run.text, italic(run), bold(run))
}

fn word_text(text: &str, italic: bool, bold: bool) -> String {
    if italic || bold {
        format!(
            "<w:r><w:rPr>{}{}</w:rPr>{}</w:r>",
            if bold { "<w:b/>" } else { "" },
            if italic { "<w:i/>" } else { "" },
            docx_words(text)
        )
    } else {
        docx_text(text)
    }
}

fn typst_run(out: &mut String, text: &str, italic: bool, bold: bool) {
    out.push_str(&format!(
        "#text(style:\"{}\",weight:\"{}\",{})",
        if italic { "italic" } else { "normal" },
        if bold { "bold" } else { "regular" },
        typst_string(text)
    ));
}

pub(crate) fn typst_string(text: &str) -> String {
    // JSON and Typst differ in their Unicode escapes. Emit Typst string
    // literals directly and leave all author-provided characters as data.
    let mut s = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => s.push_str("\\\\"),
            '"' => s.push_str("\\\""),
            '\n' => s.push_str("\\n"),
            '\r' => s.push_str("\\r"),
            '\t' => s.push_str("\\t"),
            c if c.is_control() => s.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
            c => s.push(c),
        }
    }
    s.push('"');
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{MlaDetails, Template};
    use std::fs;

    #[test]
    fn r2_text_code_in_a_note_keeps_signs() {
        let events: Vec<_> = Parser::new("```text\n{.right} value\n```").collect();
        let paper = parse(&events, &HashMap::new(), MARK, &[], &mut Vec::new(), true).unwrap();
        assert!(
            paper[0]
                .items
                .iter()
                .any(|item| matches!(item,Inline::Text(t,..) if t.contains("{.right} value")))
        );
    }
    #[test]
    fn r3_text_quoted_path() {
        assert_eq!(
            beside_the_pictures("> ![Mill](pictures/mill.png)"),
            "> ![Mill](../pictures/mill.png)"
        );
    }

    #[test]
    fn r3_text_aligned_picture() {
        let events: Vec<_> = Parser::new("{.right} ![Mill](pictures/mill.png)").collect();
        let paper = parse(&events, &HashMap::new(), MARK, &[], &mut Vec::new(), false).unwrap();
        assert!(paper.iter().any(|p| p.style == "Picture"));
    }

    /// What a private note says starts no code, so the citation is one.
    #[test]
    fn a_citation_behind_a_private_note_with_a_backtick_is_checked() {
        let d = tempfile::tempdir().unwrap();
        Template::Novel.scaffold(d.path(), Some("Tide")).unwrap();
        let p = Project::load(d.path()).unwrap();
        let mut scenes = (p.nodes.iter()).filter(|n| n.kind == crate::project::Kind::Scene);
        let scene = scenes.find(|n| n.path.starts_with(d.path().join("manuscript")));
        let scene = scene.unwrap().path.clone();
        for (body, found) in [
            ("As [@freud, p. 12] says.", 1),
            ("%% ` %% As [@freud, p. 12] says. `", 1),
            ("%% a\n```\n%% As [@freud, p. 12] says.", 1),
            ("She waits. %% As [@freud, p. 12] says. %%", 0),
            ("%% a %% As `[@freud, p. 12]` says.", 0),
        ] {
            fs::write(&scene, body).unwrap();
            let p = Project::load(d.path()).unwrap();
            let said = crate::export::citation_warnings(&p);
            let about = said.iter().filter(|s| s.contains("freud")).count();
            assert_eq!(about, found, "{body}: {said:?}");
        }
    }

    #[test]
    fn r2_text_quoted_picture_in_an_essay() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        Template::Essay.scaffold(root, Some("Tide")).unwrap();
        fs::create_dir_all(root.join("pictures")).unwrap();
        fs::write(
            root.join("pictures/mill.png"),
            crate::pictures::samples::png(2, 2),
        )
        .unwrap();
        fs::write(
            root.join("manuscript/01-Introduction.md"),
            "> ![A mill](pictures/mill.png)\n",
        )
        .unwrap();
        let mut p = Project::load(root).unwrap();
        p.meta.mla = MlaDetails {
            name: "Writer".into(),
            surname: "Writer".into(),
            instructor: "Tutor".into(),
            course: "Writing".into(),
            date: "1 May".into(),
        };
        let out = super::super::export(
            &p,
            &ExportOptions {
                docx: true,
                epub: false,
                ..Default::default()
            },
        )
        .unwrap();
        let zip = ::zip::ZipArchive::new(fs::File::open(&out.files[0]).unwrap()).unwrap();
        assert!(
            zip.file_names()
                .any(|n| n.unwrap().starts_with("word/media/"))
        );
    }
    #[test]
    fn mla_export_uses_real_page_notes_and_leaves_source_intact() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        Template::Essay
            .scaffold(root, Some("Reading and attention"))
            .unwrap();
        let settings = root.join("project.toml");
        crate::submission::save_mla(
            root,
            &MlaDetails {
                name: "Casey Lane".into(),
                surname: "Lane".into(),
                instructor: "Professor Gray".into(),
                course: "Writing 201".into(),
                date: "22 November 2026".into(),
            },
            true,
            crate::sync::Fingerprint::read(&settings),
        )
        .unwrap();
        fs::write(root.join("sources.json"), r#"[{"id":"baron","type":"article-journal","title":"Redefining Reading: The Impact of Digital Communication Media","author":[{"family":"Baron","given":"Naomi S."}],"container-title":"PMLA","volume":"128","issue":"1","issued":{"date-parts":[[2013,1]]},"page":"193-200"}]"#).unwrap();
        let source = root.join("manuscript/01-Introduction.md");
        let original = concat!(
            "Some *written* prose [@baron, p. 194].[^fn]\n\n",
            "“The number was 100&#37;&#37;” [@baron]%%wros-locator v1 ch. 3%%.\n\n",
            "%% [@private] %%\n\n[^fn]: A public note [-@baron, p. 194].\n",
        );
        fs::write(&source, original).unwrap();
        let project = Project::load(root).unwrap();
        let opts = ExportOptions {
            docx: true,
            epub: false,
            markdown: true,
            ..ExportOptions::default()
        };
        let report = super::super::preflight(&project, &opts).unwrap().report;
        assert!(
            !report.issues.iter().any(|i| i.category == "Citations"),
            "{:?}",
            report.issues
        );
        let result = super::super::export(&project, &opts).unwrap();
        assert_eq!(result.manuscript_footnotes, 1);
        let bytes = fs::read(&result.files[0]).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        use std::io::Read as _;
        let mut read = |name: &str| {
            let mut text = String::new();
            zip.by_name(name)
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            roxmltree::Document::parse(&text).unwrap();
            text
        };
        let doc = read("word/document.xml");
        let parsed = roxmltree::Document::parse(&doc).unwrap();
        let body: String = parsed
            .descendants()
            .filter(|node| node.has_tag_name("t"))
            .filter_map(|node| node.text())
            .collect();
        assert!(
            body.contains("“The number was 100%%” (Baron, ch. 3)."),
            "{body}"
        );
        assert!(doc.contains("Works Cited") && doc.contains("w:pageBreakBefore"));
        assert!(doc.contains("w:footnoteReference") && doc.contains("PMLA"));
        assert!(!doc.contains("Introduction") && !doc.contains("[@baron"));
        let note = read("word/footnotes.xml");
        assert!(note.contains("A public note") && note.contains("194"));
        assert!(!note.contains("Baron"));
        assert!(read("word/header1.xml").contains(" PAGE "));
        assert!(read("word/styles.xml").contains("Times New Roman"));
        assert!(
            fs::read_to_string(&result.files[1])
                .unwrap()
                .contains("[@baron, p. 194]")
        );
        assert_eq!(fs::read_to_string(source).unwrap(), original);
        if crate::pdf::has_typst() {
            let (layout, path) = result.mla_document.unwrap();
            crate::pdf::typst(&layout, &Pictures::default(), &path).unwrap();
            assert!(fs::read(path).unwrap().starts_with(b"%PDF-"));
        }
    }

    /// Casey writes on the last PDF while the new one is being laid out.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_pdf_written_on_while_the_next_is_made_is_kept_and_named() {
        use std::os::unix::fs::PermissionsExt as _;
        let name = "a_pdf_written_on_while_the_next_is_made_is_kept_and_named";
        if let Some(root) = std::env::var_os("WRITTEN_ON") {
            let project = Project::load(Path::new(&root)).unwrap();
            let opts = ExportOptions {
                docx: true,
                pdf: true,
                epub: false,
                markdown: false,
                ..ExportOptions::default()
            };
            let out = super::super::export(&project, &opts).unwrap();
            assert!(out.pdf_error.is_none(), "{:?}", out.pdf_error);
            let [kept] = &out.kept[..] else {
                panic!("{:?}", out.kept)
            };
            assert_eq!(fs::read(kept).unwrap(), b"written on\n");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("essay");
        fs::create_dir(&root).unwrap();
        Template::Essay.scaffold(&root, Some("Tides")).unwrap();
        let details = MlaDetails {
            name: "Casey Lane".into(),
            surname: "Lane".into(),
            instructor: "Professor Gray".into(),
            course: "Writing 201".into(),
            date: "22 November 2026".into(),
        };
        let settings = crate::sync::Fingerprint::read(&root.join("project.toml"));
        crate::submission::save_mla(&root, &details, true, settings).unwrap();
        fs::write(root.join("manuscript/01-Introduction.md"), "The sea.\n").unwrap();
        let bin = dir.path().join("typst-fixture");
        fs::write(dir.path().join("LiberationSerif-Regular.ttf"), []).unwrap();
        let script = r#"#!/bin/sh
for last do :; done
for word in "$WRITTEN_ON"/exports/*.docx; do echo written on > "${word%.docx}.pdf"; done
printf '%%PDF-new' > "$last"
"#;
        fs::write(&bin, script).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &format!("export::mla::tests::{name}")])
            .env("WRITTEN_ON", &root)
            .env("WROS_TYPST", bin)
            .env("WROS_MLA_FONT_DIR", dir.path())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    fn a_dot_in_italics_is_no_item_of_a_paper() {
        let source = "*• Lamp*\n\n**• Key**\n\n• Boots";
        let events: Vec<_> = Parser::new_ext(source, Options::ENABLE_TABLES).collect();
        let paper = parse(&events, &HashMap::new(), MARK, &[], &mut Vec::new(), false).unwrap();
        let said: Vec<&str> = paper.iter().map(|p| p.style).collect();
        assert_eq!(said, ["Normal", "Normal", "ListItem"]);
    }

    #[test]
    fn a_paper_keeps_its_lists_its_sides_and_its_lines() {
        let source = "One line.\nAnother.\n\n1. *Lamp*\n2. Key\nAfter it.\n• Boots\n\
                      {.right} 4 May\nTwo \\\nlines.\n- Hello, she said.";
        let events: Vec<_> = Parser::new_ext(source, Options::ENABLE_TABLES).collect();
        let paper = parse(&events, &HashMap::new(), MARK, &[], &mut Vec::new(), false).unwrap();
        let said: Vec<(&str, String)> = (paper.iter())
            .map(|p| {
                let words = p.items.iter().map(|item| match item {
                    Inline::Text(text, ..) => text.as_str(),
                    Inline::Break => "/",
                    _ => "?",
                });
                (p.style, words.collect())
            })
            .collect();
        assert_eq!(
            said,
            [
                ("Normal", "One line."),
                ("Normal", "Another."),
                ("ListItem", "1.\tLamp"),
                ("ListItem", "2.\tKey"),
                ("Normal", "After it."),
                ("ListItem", "•\tBoots"),
                ("RightAligned", "4 May"),
                ("Normal", "Two /lines."),
                ("Normal", "- Hello, she said."),
            ]
            .map(|(style, words)| (style, words.to_string()))
        );
    }

    #[test]
    fn the_hyphen_of_an_item_stands_before_code_notes_and_links() {
        let source = "- `Lamp` now\n- `Key`\n- [^a] noted\n\
                      - [](https://example.invalid/mill) linked\n\n[^a]: A note.";
        let paper = footnote_source::with_scene(source, |events, notes| {
            parse(events, notes, MARK, &[], &mut Vec::new(), false)
        });
        let said: Vec<String> = (paper.unwrap().unwrap().iter())
            .map(|p| {
                let words = p.items.iter().map(|item| match item {
                    Inline::Text(text, ..) => text.as_str(),
                    _ => "*",
                });
                words.collect()
            })
            .collect();
        assert_eq!(
            said,
            [
                "- Lamp now",
                "- Key",
                "- * noted",
                "-  (https://example.invalid/mill) linked"
            ]
        );
    }

    #[test]
    fn a_picture_in_a_box_of_code_keeps_its_place_in_markdown() {
        let mill = "![A mill](pictures/mill.png)";
        for fence in ["```", "~~~"] {
            assert_eq!(
                beside_the_pictures(&format!("{fence}\n{mill}\n{fence}\n\n{mill}\n")),
                format!("{fence}\n{mill}\n{fence}\n\n![A mill](../pictures/mill.png)\n")
            );
        }
    }

    #[test]
    fn mla_word_and_typst_exports_keep_literal_three_hyphens_in_works_cited() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        Template::Essay
            .scaffold(root, Some("Reading and attention"))
            .unwrap();
        let settings = root.join("project.toml");
        crate::submission::save_mla(
            root,
            &MlaDetails {
                name: "Casey Lane".into(),
                surname: "Lane".into(),
                instructor: "Professor Gray".into(),
                course: "Writing 201".into(),
                date: "22 November 2026".into(),
            },
            true,
            crate::sync::Fingerprint::read(&settings),
        )
        .unwrap();
        fs::write(
            root.join("sources.json"),
            r#"[
                {"id":"shore","type":"book","title":"Shore Walks","author":[{"family":"Rao","given":"Mira"}],"issued":{"date-parts":[[2021]]}},
                {"id":"river","type":"book","title":"River Walks","author":[{"family":"Rao","given":"Mira"}],"issued":{"date-parts":[[2019]]}}
            ]"#,
        )
        .unwrap();
        fs::write(
            root.join("manuscript/01-Introduction.md"),
            "First claim [@river, p. 4]. Second claim [@shore, p. 9].\n",
        )
        .unwrap();
        let project = Project::load(root).unwrap();
        let opts = ExportOptions {
            docx: true,
            pdf: false,
            epub: false,
            markdown: true,
            ..ExportOptions::default()
        };
        let result = super::super::export(&project, &opts).unwrap();

        // Word (.docx): literal "---." in word/document.xml, never em dashes.
        let docx_bytes = fs::read(&result.files[0]).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(docx_bytes)).unwrap();
        let mut doc_xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut doc_xml)
            .unwrap();
        let parsed_doc = roxmltree::Document::parse(&doc_xml).unwrap();
        let wc_paragraphs: Vec<String> = parsed_doc
            .descendants()
            .filter(|n| n.has_tag_name("p"))
            .filter(|p| {
                p.descendants().any(|d| {
                    d.has_tag_name("pStyle") && d.attribute("val") == Some("MlaWorksCited")
                })
            })
            .map(|p| {
                p.descendants()
                    .filter(|d| d.has_tag_name("t"))
                    .filter_map(|t| t.text())
                    .collect::<String>()
            })
            .collect();
        assert_eq!(wc_paragraphs.len(), 2, "{wc_paragraphs:?}");
        assert!(
            wc_paragraphs[0].starts_with("Rao, Mira. River Walks"),
            "{wc_paragraphs:?}"
        );
        assert!(
            wc_paragraphs[1].starts_with("---. Shore Walks"),
            "Word Works Cited missing literal ---: {wc_paragraphs:?}"
        );
        assert!(
            !doc_xml.contains("———") && !doc_xml.contains('—') && !doc_xml.contains('–'),
            "Word Works Cited converted hyphens to dashes: {doc_xml}"
        );

        // Typst (.typ -> PDF): emitted inside a Typst string literal so smart punctuation
        // never turns "---" into an em or en dash.
        let (typst, _) = result.mla_document.unwrap();
        assert!(
            typst.contains(r#"#text(style:"normal",weight:"regular","---")#text(style:"normal",weight:"regular",". ")"#),
            "Typst Works Cited missing quoted ---: {typst}"
        );
        assert!(
            !typst.contains("———") && !typst.contains('—') && !typst.contains('–'),
            "Typst Works Cited converted hyphens to dashes: {typst}"
        );
    }
}
