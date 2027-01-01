//! Manuscript footnotes over the maintained Markdown parser and existing DOCX
//! package writer. No source rewrite, external resource fetch or converter.
use super::footnote_source::{Lists, Sign};
use super::*;
use anyhow::ensure;
use pulldown_cmark::{Event, Tag, TagEnd};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Footnotes {
    notes: Vec<String>,
    bytes: usize,
    pub pictures: Pictures,
    pub drawings: usize,
}

impl Footnotes {
    pub fn with(pictures: &Pictures) -> Footnotes {
        Footnotes {
            pictures: pictures.clone(),
            ..Footnotes::default()
        }
    }

    pub fn scene(
        &mut self,
        source: &str,
        front: bool,
        look: &Look,
        first: &mut bool,
    ) -> Result<Option<Vec<Para>>> {
        super::footnote_source::with_scene(source, |body, definitions| {
            self.render(body, definitions, false, front, look, first)
        })
    }

    fn render<'a>(
        &mut self,
        events: &[Event<'a>],
        definitions: &HashMap<String, Vec<Event<'a>>>,
        note: bool,
        front: bool,
        look: &Look,
        first: &mut bool,
    ) -> Result<Vec<Para>> {
        let mut out = Vec::new();
        let mut current: Option<Para> = None;
        let mut emphasis = 0usize;
        let mut strong = 0usize;
        let mut quote = 0usize;
        let mut heading = false;
        let mut heading_level = 1usize;
        let mut code = false;
        let mut links = Vec::new();
        let mut previous = None;
        let mut lists = Lists::default();
        // What stands before the words of the paragraph to come.
        let mut sign: Option<Sign> = None;
        let mut typed = String::new();
        let flush = |current: &mut Option<Para>, out: &mut Vec<Para>| {
            if let Some(p) = current.take() {
                out.push(p);
            }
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
                    Event::FootnoteReference(_) | Event::End(TagEnd::Link) | Event::HardBreak
                )
            {
                let p = paragraph(
                    &mut current,
                    note,
                    front,
                    heading,
                    quote,
                    look,
                    first,
                    &mut sign,
                );
                p.runs.push_str(&docx_text(&typed));
                typed.clear();
            }
            match event {
                Event::Start(Tag::Image { .. })
                    if !note && let Some((paras, more)) = self.picture(events, i, look) =>
                {
                    flush(&mut current, &mut out);
                    previous = None;
                    out.extend(paras);
                    skip = more;
                    *first = true;
                }
                Event::Start(Tag::Paragraph) => {
                    flush(&mut current, &mut out);
                    previous = None;
                }
                Event::End(TagEnd::Paragraph) => {
                    flush(&mut current, &mut out);
                }
                Event::Start(Tag::Heading { level, .. }) => {
                    flush(&mut current, &mut out);
                    previous = None;
                    heading = true;
                    heading_level = *level as usize;
                    *first = true;
                }
                Event::End(TagEnd::Heading(_)) => {
                    if current.is_none() {
                        out.push(Para::new(
                            if note {
                                "FootnoteText"
                            } else if heading_level == 1 {
                                "SceneBreak"
                            } else {
                                "Normal"
                            },
                            docx_text(&"#".repeat(heading_level)),
                        ));
                    }
                    flush(&mut current, &mut out);
                    heading = false;
                    *first = true;
                }
                Event::Start(Tag::BlockQuote(_)) => {
                    quote += 1;
                }
                Event::End(TagEnd::BlockQuote(_)) => {
                    flush(&mut current, &mut out);
                    quote = quote.saturating_sub(1);
                    *first = true;
                }
                Event::Start(Tag::CodeBlock(_)) => {
                    flush(&mut current, &mut out);
                    previous = None;
                    code = true;
                }
                Event::End(TagEnd::CodeBlock) => {
                    flush(&mut current, &mut out);
                    code = false;
                }
                Event::Start(Tag::Emphasis) => emphasis += 1,
                Event::End(TagEnd::Emphasis) => emphasis = emphasis.saturating_sub(1),
                Event::Start(Tag::Strong) => strong += 1,
                Event::End(TagEnd::Strong) => strong = strong.saturating_sub(1),
                Event::Start(Tag::Link { dest_url, .. }) => links.push(dest_url.to_string()),
                Event::End(TagEnd::Link) => {
                    let url = links
                        .pop()
                        .ok_or_else(|| anyhow::anyhow!("link target unavailable"))?;
                    if !url.is_empty() {
                        let p = paragraph(
                            &mut current,
                            note,
                            front,
                            heading,
                            quote,
                            look,
                            first,
                            &mut sign,
                        );
                        p.runs.push_str(&run(
                            &format!(" ({url})"),
                            look,
                            strong > 0,
                            emphasis > 0,
                            false,
                            &mut previous,
                            true,
                        ));
                    }
                }
                Event::Start(Tag::List(start)) if !note => {
                    flush(&mut current, &mut out);
                    lists.open(*start);
                }
                Event::End(TagEnd::List(_)) if !note => lists.close(),
                Event::Start(Tag::Item) if !note => {
                    flush(&mut current, &mut out);
                    previous = None;
                    (sign, typed) = lists.next();
                }
                Event::End(TagEnd::Item) if !note => {
                    flush(&mut current, &mut out);
                    (sign, typed) = (None, String::new());
                    *first = true;
                }
                Event::Text(text) | Event::Code(text) => {
                    let plain = !heading && !code && matches!(event, Event::Text(_));
                    let mut text = format!("{}{text}", std::mem::take(&mut typed));
                    if plain
                        && current.is_none()
                        && sign.is_none()
                        // In italics, bold or a link it's a word.
                        && emphasis + strong + links.len() == 0
                        && let Some((found, words)) = Sign::take(&text)
                    {
                        sign = Some(found);
                        text = words.to_string();
                    }
                    let p = paragraph(
                        &mut current,
                        note,
                        front,
                        heading,
                        quote,
                        look,
                        first,
                        &mut sign,
                    );
                    p.runs.push_str(&run(
                        &text,
                        look,
                        strong > 0 || (note && heading),
                        emphasis > 0,
                        code || matches!(event, Event::Code(_)),
                        &mut previous,
                        code || matches!(event, Event::Code(_)),
                    ));
                }
                Event::SoftBreak if !note => {
                    flush(&mut current, &mut out);
                    previous = None;
                }
                Event::SoftBreak => {
                    paragraph(
                        &mut current,
                        note,
                        front,
                        heading,
                        quote,
                        look,
                        first,
                        &mut sign,
                    )
                    .runs
                    .push_str(&run(
                        " ",
                        look,
                        strong > 0,
                        emphasis > 0,
                        false,
                        &mut previous,
                        false,
                    ));
                }
                Event::HardBreak => {
                    paragraph(
                        &mut current,
                        note,
                        front,
                        heading,
                        quote,
                        look,
                        first,
                        &mut sign,
                    )
                    .runs
                    .push_str("<w:r><w:br/></w:r>");
                    previous = None;
                }
                Event::Rule => {
                    flush(&mut current, &mut out);
                    out.push(Para::new(
                        if note { "FootnoteText" } else { "SceneBreak" },
                        docx_text("#"),
                    ));
                    *first = true;
                    previous = None;
                }
                Event::FootnoteReference(label) => {
                    ensure!(
                        !note,
                        "nested footnote references cannot be rendered in Word/PDF; choose Markdown only"
                    );
                    let definition = definitions
                        .get(&crate::footnotes::normalize(label))
                        .ok_or_else(|| anyhow::anyhow!("footnote definition unavailable"))?;
                    let mut first_note = false;
                    let paragraphs =
                        self.render(definition, definitions, true, true, look, &mut first_note)?;
                    let reference = self.add(paragraphs)?;
                    paragraph(
                        &mut current,
                        false,
                        front,
                        heading,
                        quote,
                        look,
                        first,
                        &mut sign,
                    )
                    .runs
                    .push_str(&reference);
                }
                Event::Html(_)
                | Event::InlineHtml(_)
                | Event::Start(_)
                | Event::End(_)
                | Event::TaskListMarker(_)
                | Event::InlineMath(_)
                | Event::DisplayMath(_) => {
                    bail!(
                        "this footnoted scene contains an unsupported Markdown structure (such as a list, image, table or raw HTML); choose Markdown only"
                    );
                }
            }
        }
        flush(&mut current, &mut out);
        Ok(out)
    }

    /// A picture on a line of its own, and how many events more it takes.
    fn picture(&mut self, events: &[Event], at: usize, look: &Look) -> Option<(Vec<Para>, usize)> {
        let (line, more) = super::footnote_source::picture_at(events, at)?;
        let paras = drawn::word_paras(&mut self.drawings, &self.pictures, alone(&line)?, look)?;
        Some((paras, more))
    }

    pub(super) fn add(&mut self, mut paragraphs: Vec<Para>) -> Result<String> {
        ensure!(
            self.notes.len() < 4096,
            "document exceeds 4096 page footnotes"
        );
        let id = self.notes.len() + 1;
        let first = paragraphs
            .first_mut()
            .context("empty page-footnote definition; choose Markdown only")?;
        first.runs.insert_str(0, "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space=\"preserve\"> </w:t></w:r>");
        let content = paragraphs
            .iter()
            .map(|p| p.xml(None, 240))
            .collect::<String>();
        ensure!(
            self.bytes.saturating_add(content.len()) <= 16 * 1024 * 1024,
            "page footnotes exceed 16 MiB rendered content"
        );
        self.bytes += content.len();
        self.notes.push(format!(
            "<w:footnote w:id=\"{id}\">{content}</w:footnote>\n"
        ));
        Ok(format!(
            "<w:r><w:rPr><w:rStyle w:val=\"FootnoteReference\"/></w:rPr><w:footnoteReference w:id=\"{id}\"/></w:r>"
        ))
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }
    pub fn notes(&self) -> &[String] {
        &self.notes
    }
    pub fn len(&self) -> usize {
        self.notes.len()
    }
    pub fn xml(&self) -> String {
        format!(
            "{XML_HEAD}<w:footnotes xmlns:w=\"{W_NS}\"><w:footnote w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>{}</w:footnotes>\n",
            self.notes.concat()
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn paragraph<'a>(
    current: &'a mut Option<Para>,
    note: bool,
    front: bool,
    heading: bool,
    quote: usize,
    look: &Look,
    first: &mut bool,
    sign: &mut Option<Sign>,
) -> &'a mut Para {
    current.get_or_insert_with(|| {
        if let Some(sign) = sign.take() {
            let mark = sign.mark.as_deref();
            if !note && quote == 0 && sign.side == Side::Left {
                *first = true;
                return Para::new("ListItem", docx_item(mark.unwrap_or_default(), look));
            }
            let style = match sign.side {
                _ if note => "FootnoteText",
                Side::Left => "Quote",
                side => docx_side(side),
            };
            *first = !note;
            let mark = mark.map(|m| format!("{m} ")).unwrap_or_default();
            return Para::new(style, docx_text(&look.text(&mark)));
        }
        let style = if note {
            "FootnoteText"
        } else if heading {
            "Centered"
        } else if quote > 0 {
            "Quote"
        } else if front || (*first && look.flush_first) {
            "Unindented"
        } else {
            "Normal"
        };
        if !heading {
            *first = false;
        }
        Para::new(style, String::new())
    })
}
fn run(
    text: &str,
    look: &Look,
    bold: bool,
    italic: bool,
    code: bool,
    previous: &mut Option<char>,
    literal: bool,
) -> String {
    let typeset = if literal {
        Cow::Borrowed(text)
    } else {
        typeset::line_after(text, look.hyphen, *previous)
    };
    let displayed = if literal {
        typeset
    } else {
        Cow::Owned(look.text(&typeset).into_owned())
    };
    *previous = displayed.chars().last().or(*previous);
    let mut out = String::from("<w:r><w:rPr>");
    if bold {
        out.push_str("<w:b/>");
    }
    if italic {
        out.push_str(if look.classic {
            "<w:u w:val=\"single\"/>"
        } else {
            "<w:i/>"
        });
    }
    if code {
        out.push_str("<w:rFonts w:ascii=\"Courier New\" w:hAnsi=\"Courier New\"/>");
    }
    out.push_str("</w:rPr>");
    out.push_str(&docx_words(&displayed));
    out.push_str("</w:r>");
    out
}
