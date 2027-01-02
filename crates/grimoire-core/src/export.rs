//! Export: the manuscript as files a reader can open, with no other tools.
//!
//! - **DOCX in standard manuscript format** (Shunn's modern novel format) —
//!   what agents and editors ask for: Times New Roman 12pt, double-spaced,
//!   half-inch first-line indents, one-inch margins, a running
//!   `Surname / KEYWORD / page` header, chapters opening a third of the way
//!   down a fresh page, `#` for a scene break and `END` at the end.
//! - **EPUB 3** with an EPUB 2 table of contents alongside, so the same file
//!   opens in current readers and in the older ones still on people's shelves.
//! - **Shunn Markdown**, the same text `grimoire compile` writes.
//!
//! All of them are drawn from one [`Book`], built by the same walk `compile`
//! uses — in short:
//!
//! - a folder holding scenes is a chapter, one holding chapters is a part;
//! - `compile: false` scenes stay out, and so do empty scenes, chapters with
//!   nothing written in them, and parts with no chapters — a template's
//!   twenty-four untouched chapters never become twenty-four blank pages;
//! - a scene break goes only between two scenes that have words in them;
//! - `%% notes %%` come out; a TK stays in, since a hole silently closed up
//!   is worse than one left showing — and [`tks`] lists them before export;
//! - book typography — curly quotes, real dashes, ellipses ([`crate::typeset`])
//!   — is done once, here, for every format (the classic Courier manuscript
//!   turns it back into typewriter marks);
//! - a Prologue, Epilogue or Interlude keeps its own heading and takes no
//!   chapter number;
//! - front matter replaces the generated title page;
//! - choosing some parts, or a submission sample ([`Scope`]), never
//!   renumbers the chapters, and the title page still gives the whole book's
//!   word count.

use anyhow::{Context, Result, bail};
use std::borrow::Cow;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::clean::Side;
use crate::codex;
use crate::manuscript::{Section, commas, numbered, rounded_words, section_of, spell};
use crate::notes;
use crate::pictures::{Alone, alone};
use crate::project::{Kind, Node, Project};
use crate::prose::{heading_sign, inline, is_scene_break, plain, without_links};
use crate::submission::{
    ChapterHeading, Contact, FirstParagraph, Format, Manuscript, Paper, Spacing,
};
use crate::typeset;
pub use drawn::Pictures;

mod docx_footnotes;
mod drawn;
mod epub_footnotes;
mod footnote_source;
mod mla;
pub(crate) mod noted;
pub mod page;
mod pages;

pub(crate) use mla::typst_string;

/// Roughly how much of a novel fits on one double-spaced manuscript page.
const WORDS_PER_PAGE: usize = 250;

#[derive(Debug, Clone)]
pub struct ExportOptions {
    pub docx: bool,
    /// The manuscript DOCX converted to PDF by LibreOffice ([`crate::pdf`]).
    /// Implies the DOCX.
    pub pdf: bool,
    pub epub: bool,
    pub markdown: bool,
    /// The print edition: a DOCX laid out as a book, and a PDF from it when
    /// LibreOffice is installed. See [`crate::export_print`].
    pub paperback: bool,
    /// Make the paperback's PDF here, as part of the export. The app sets
    /// this off and makes it on a thread of its own from
    /// [`Exported::paperback_document`], so the screen doesn't freeze.
    pub paperback_pdf: bool,
    /// Trim size for the paperback, overriding novel.toml's `[paperback]`.
    pub trim: Option<crate::export_print::Trim>,
    /// Node indices of the top-level parts to include, as [`parts`] lists
    /// them. `None` is the whole book.
    pub parts: Option<Vec<usize>>,
    /// All of it, or the sample an agent asked for.
    pub scope: Scope,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            docx: true,
            pdf: false,
            epub: true,
            markdown: false,
            paperback: false,
            paperback_pdf: true,
            trim: None,
            parts: None,
            scope: Scope::Whole,
        }
    }
}

/// How much of the book: agents ask for "the first three chapters", or "the
/// first fifty pages" (about 12,500 words).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    #[default]
    Whole,
    /// Chapters `from` to `to` by their numbers, counting from 1, with any
    /// unnumbered chapter — a prologue, an interlude — that falls among them.
    /// A prologue comes with chapter 1; an epilogue with the last chapter.
    Chapters { from: usize, to: usize },
    /// From the start, a whole scene at a time, until at least this many words.
    Words(usize),
}

impl Scope {
    /// The first `n` chapters.
    pub fn first(n: usize) -> Scope {
        Scope::Chapters {
            from: 1,
            to: n.max(1),
        }
    }

    /// "the whole book", "chapters 1–3", "the first 10,000 words".
    pub fn describe(&self) -> String {
        match *self {
            Scope::Whole => "the whole project".into(),
            Scope::Chapters { from: 1, to: 1 } => "the first chapter".into(),
            Scope::Chapters { from: 1, to } => format!("the first {to} chapters"),
            Scope::Chapters { from, to } if from == to => format!("chapter {from}"),
            Scope::Chapters { from, to } => format!("chapters {from}–{to}"),
            Scope::Words(n) => format!("the first {} words", commas(n)),
        }
    }

    /// What a sample adds to its file name.
    fn file_suffix(&self) -> String {
        match *self {
            Scope::Whole => String::new(),
            Scope::Chapters { from, to } if from == to => format!("_Chapter-{from}"),
            Scope::Chapters { from, to } => format!("_Chapters-{from}-{to}"),
            Scope::Words(n) => format!("_First-{n}-Words"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Exported {
    pub files: Vec<PathBuf>,
    pub words: usize,
    pub chapters: usize,
    /// About how many manuscript pages: ~250 words a page, plus the title
    /// page, and a page for each chapter opener and part heading.
    pub pages: usize,
    /// Where the TKs still in the exported text are, one line each.
    pub tks: Vec<String>,
    /// Scenes, chapters and parts left out because nothing was written in them.
    pub empty: usize,
    /// Files of an earlier export that somebody worked in, where they are
    /// now. See [`crate::made`].
    pub kept: Vec<PathBuf>,
    /// The PDF couldn't be made, and why. The other files were still written.
    pub pdf_error: Option<String>,
    /// Anything else worth saying about what was (or wasn't) written, e.g.
    /// that the paperback's PDF needs LibreOffice.
    pub notes: Vec<String>,
    /// Actual page-note references serialized into the manuscript Word file.
    pub manuscript_footnotes: usize,
    /// With `paperback_pdf` off: the paperback's LibreOffice document and
    /// where its PDF belongs, for the caller to hand to
    /// [`crate::export_print::to_pdf`].
    pub paperback_document: Option<(String, PathBuf)>,
    /// Prepared Typst layout for the desk's background PDF worker.
    pub mla_document: Option<(String, PathBuf)>,
    /// The manuscript and the paperback as Typst, for a PDF without
    /// LibreOffice ([`crate::pdf::print`]).
    pub manuscript_typst: Option<String>,
    pub paperback_typst: Option<String>,
    /// For the PDFs that are still to be made.
    pub pictures: Pictures,
}

/// The book's top-level parts (acts), in order: node index and title.
pub fn parts(p: &Project) -> Vec<(usize, String)> {
    manuscript_roots(p)
        .filter(|&i| p.nodes[i].kind == Kind::Container && section_of(p, i) == Section::Part)
        .map(|i| (i, p.nodes[i].title.clone()))
        .collect()
}

/// The TKs the export would carry, where they are — to warn before it runs.
pub fn tks(p: &Project, opts: &ExportOptions) -> Result<Vec<String>> {
    Ok(book(p, opts.parts.as_deref(), opts.scope)?.tks)
}

/// Raw compilation retains citation syntax and reports unresolved references.
pub fn citation_warnings(p: &Project) -> Vec<String> {
    let Ok(selected) = book(p, None, Scope::Whole) else {
        return Vec::new();
    };
    let options = ExportOptions {
        docx: false,
        epub: false,
        markdown: true,
        ..ExportOptions::default()
    };
    mla::issues(p, &selected, &options)
        .into_iter()
        .map(|issue| match issue.scene_title.as_ref().zip(issue.line) {
            Some((file, line)) => format!("{file}:{line}: {}", issue.message),
            None => issue.message,
        })
        .collect()
}

pub struct ExportPreflight {
    pub report: crate::preflight::PreflightReport,
}

/// Review original source selected for export. Indices are transient and are
/// never persisted or used for navigation. This is not a rendered-output check.
pub fn preflight(p: &Project, opts: &ExportOptions) -> Result<ExportPreflight> {
    ensure_available(p, opts.parts.as_deref(), &editions(opts))?;
    if !(opts.docx || opts.pdf || opts.epub || opts.markdown || opts.paperback) {
        bail!("nothing to review — choose at least one export format");
    }
    let selected = book(p, opts.parts.as_deref(), opts.scope)?;
    if selected.pieces.is_empty() {
        bail!("there's nothing written to export yet");
    }
    let mut indices = selected.source_indices.clone();
    for (i, n) in p.nodes.iter().enumerate() {
        if p.meta.uses_mla() || n.kind != Kind::Scene || !n.compile {
            continue;
        }
        let edition = edition_of(p, n);
        let enabled = |e| edition.is_none_or(|actual| actual == e);
        let included = (n.front_matter
            && (((opts.docx || opts.pdf || opts.markdown) && enabled(Edition::Manuscript))
                || (opts.epub && enabled(Edition::Ebook))
                || (opts.paperback && enabled(Edition::Paperback))))
            || (n.area == crate::project::Area::BackMatter
                && ((opts.epub && enabled(Edition::Ebook))
                    || (opts.paperback && enabled(Edition::Paperback))));
        if included && !prose(p, &n.body, p.meta.manuscript.spaced_hyphen).is_empty() {
            indices.push(i);
        }
    }
    indices.sort_unstable();
    indices.dedup();
    let mut bytes = 0usize;
    for &i in &indices {
        let n = &p.nodes[i];
        bytes = bytes.saturating_add(n.body.len());
        if n.body.len() > 2 * 1024 * 1024 || n.body.matches("[^").count() > 8192 {
            bail!(
                "preflight limit exceeded (2 MiB or 8192 footnote markers per scene); no partial report"
            );
        }
    }
    if indices.len() > 512 || bytes > 16 * 1024 * 1024 {
        bail!("preflight limit exceeded (512 scenes or 16 MiB); no partial report");
    }
    let mut citation_issues = mla::issues(p, &selected, opts);
    if p.meta.uses_mla()
        && (opts.docx || opts.pdf)
        && citation_issues.is_empty()
        && let Err(error) = mla::validate(p, &selected)
    {
        citation_issues.push(crate::preflight::PreflightIssue {
            severity: crate::preflight::PreflightSeverity::Error,
            category: "MLA 9".into(),
            scene_title: None,
            scene_id: None,
            line: None,
            message: format!("{error:#}"),
        });
    }
    let scenes = indices
        .into_iter()
        .map(|i| {
            let n = &p.nodes[i];
            let place = n
                .path
                .strip_prefix(&p.root)
                .map_or_else(|_| n.title.clone(), |path| path.display().to_string());
            (i, place, n.body.clone())
        })
        .collect::<Vec<_>>();
    let mut known_targets = std::collections::BTreeSet::new();
    for (idx, n) in p.nodes.iter().enumerate() {
        if !p.in_trash(idx) {
            known_targets.insert(n.title.to_lowercase());
            if let Ok(rel) = n.path.strip_prefix(&p.root) {
                known_targets.insert(rel.to_string_lossy().replace('\\', "/").to_lowercase());
                if let Some(stem) = rel.file_stem().and_then(|s| s.to_str()) {
                    known_targets.insert(stem.to_lowercase());
                }
            }
        }
    }
    let continuity = if crate::continuity::ContinuityStore::path(&p.root).exists() {
        Some(crate::continuity::ContinuityStore::load(&p.root)?)
    } else {
        None
    };
    let annotations = if crate::annotations::AnnotationStore::path(&p.root).exists() {
        Some(crate::annotations::AnnotationStore::load(&p.root)?)
    } else {
        None
    };
    let review_notes = if p.root.join(crate::review_notes::PATH).exists() {
        Some(crate::review_notes::ReviewNotes::load(&p.root)?)
    } else {
        None
    };
    let mut report = crate::preflight::run_unified_preflight(
        &scenes,
        &crate::preflight::PreflightContext {
            continuity: continuity.as_ref().map(|s| &s.value),
            annotations: annotations.as_ref().map(|s| &s.value),
            review_notes: review_notes.as_ref().map(|s| &s.value),
            known_targets: Some(&known_targets),
            project_root: Some(&p.root),
        },
    )?;
    if (opts.epub || opts.paperback)
        && !p.meta.ebook.cover.trim().is_empty()
        && find_cover(p).is_none()
    {
        if report.issues.len() >= 512 {
            bail!("preflight issue limit exceeded; no partial report");
        }
        report.issues.push(crate::preflight::PreflightIssue {
            severity: crate::preflight::PreflightSeverity::Error,
            category: "Assets".into(),
            scene_id: None,
            scene_title: Some(
                crate::project_files::path(&p.root, crate::project_files::FileKind::Settings)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into(),
            ),
            line: None,
            message: format!(
                "Configured ebook cover '{}' is missing or is not a valid JPEG/PNG inside the project.",
                p.meta.ebook.cover.trim()
            ),
        });
    }
    if report.issues.len() + citation_issues.len() > 512 {
        bail!("preflight issue limit exceeded; no partial report");
    }
    report.issues.extend(citation_issues);
    Ok(ExportPreflight { report })
}

/// Every picture this export shows, read before anything is written.
fn pictures_of(p: &Project, b: &Book, opts: &ExportOptions) -> Result<Pictures> {
    let mut others = Vec::new();
    if p.meta.uses_mla() {
        // The MLA reader also recognises a picture inside a quotation.
        for &i in &b.source_indices {
            let body = &p.nodes[i].body;
            if !body.contains("![") {
                continue;
            }
            let text = notes::strip_notes(body);
            let text = footnote_source::literal_unclosed_fences(&text);
            let events: Vec<_> = pulldown_cmark::Parser::new_ext(
                &text,
                pulldown_cmark::Options::ENABLE_TABLES | pulldown_cmark::Options::ENABLE_FOOTNOTES,
            )
            .collect();
            for at in 0..events.len() {
                if let Some((line, _)) = footnote_source::picture_at(&events, at) {
                    others.push(Cow::Owned(line));
                }
            }
        }
    } else {
        for edition in editions(opts) {
            others.extend(front_pages(p, edition));
            if edition != Edition::Manuscript {
                others.extend(back_pages(p, edition));
            }
        }
    }
    let scenes = b.pieces.iter().flat_map(|piece| match piece {
        // A paper reads its own, above.
        _ if p.meta.uses_mla() => &[][..],
        Piece::Part { .. } => &[][..],
        Piece::Chapter { scenes, .. } => &scenes[..],
        Piece::Scene(scene) => std::slice::from_ref(scene),
    });
    let hyphen = (!p.meta.uses_mla()).then_some(p.meta.manuscript.spaced_hyphen);
    let texts = scenes.chain(&others).map(|text| &**text);
    let noted: Vec<String> = texts.clone().flat_map(footnote_source::pictures).collect();
    let texts = texts.chain(noted.iter().map(String::as_str));
    Pictures::of(&p.root, texts, hyphen)
}

/// Write the chosen formats to `<book>/exports/`.
#[expect(
    clippy::expect_used,
    reason = "Word bytes are prepared under the same docx or PDF condition"
)]
pub fn export(p: &Project, opts: &ExportOptions) -> Result<Exported> {
    ensure_available(p, opts.parts.as_deref(), &editions(opts))?;
    if !(opts.docx || opts.pdf || opts.epub || opts.markdown || opts.paperback) {
        bail!("nothing to export. Choose Word, PDF, Paperback, EPUB or Markdown");
    }
    let mut book = book(p, opts.parts.as_deref(), opts.scope)?;
    if book.pieces.is_empty() {
        bail!("there's nothing written to export yet");
    }
    if !crate::project::is_here(&p.root) {
        bail!(crate::project::AWAY);
    }
    book.pictures = pictures_of(p, &book, opts)?;
    if p.meta.uses_mla() {
        return mla::export(p, &book, opts);
    }
    let citation_issues = mla::issues(p, &book, opts);
    if let Some(issue) = citation_issues
        .iter()
        .find(|i| i.severity == crate::preflight::PreflightSeverity::Error)
    {
        bail!("{}", issue.message);
    }
    // Validate/serialize Word before creating any output, including companion
    // formats. Invalid or unsupported note structures cannot publish a partial
    // export which looks complete.
    let manuscript_docx = if opts.docx || opts.pdf {
        Some(docx(&book)?)
    } else {
        None
    };
    // Prepare the EPUB before any companion output. Restore the manuscript
    // edition even when validation fails in ebook-only front/back matter.
    let ebook = if opts.epub {
        let submission = std::mem::replace(&mut book.front, front_pages(p, Edition::Ebook));
        let result = epub_with(
            &book,
            &Extras {
                meta: &p.meta.ebook,
                back: back_pages(p, Edition::Ebook),
                cover: find_cover(p),
            },
        );
        book.front = submission;
        Some(result?)
    } else {
        None
    };
    let dir = p.root.join("exports");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let stem = format!(
        "{}{}",
        slug(book.name),
        scope_suffix(&book, opts.parts.is_some(), opts.scope)
    );
    let manuscript = manuscript_stem(&book, opts.parts.is_some(), opts.scope);

    let mut files = Vec::new();
    let mut kept = Vec::new();
    let mut put = |name: &str, bytes: &[u8]| -> Result<PathBuf> {
        let path = dir.join(name);
        kept.extend(crate::made::put(&p.root, &path, bytes)?);
        files.push(path.clone());
        Ok(path)
    };
    let mut pdf_error = None;
    if opts.docx || opts.pdf {
        let docx_path = put(
            &format!("{manuscript}.docx"),
            &manuscript_docx.as_ref().expect("Word edition prepared").0,
        )?;
        if opts.pdf && crate::pdf::has_typst() {
            let path = docx_path.with_extension("pdf");
            let document = &manuscript_docx.as_ref().expect("Word edition prepared").2;
            match crate::pdf::print(document, &book.pictures, &path) {
                Ok(aside) => {
                    kept.extend(aside);
                    files.push(path);
                }
                Err(e) => pdf_error = Some(format!("{e:#}")),
            }
        } else if opts.pdf {
            match crate::pdf::find() {
                None => pdf_error = Some(crate::pdf::HOW_TO_GET.to_string()),
                Some(office) => {
                    let old = docx_path.with_extension("pdf");
                    kept.extend(crate::made::step_aside(&p.root, &old)?);
                    match crate::pdf::convert(&office, &docx_path) {
                        Ok(pdf) => {
                            kept.extend(pdf.kept);
                            files.push(pdf.file);
                        }
                        Err(e) => pdf_error = Some(format!("{e:#}")),
                    }
                }
            }
        }
    }
    let mut put = |name: &str, bytes: &[u8]| -> Result<()> {
        let path = dir.join(name);
        kept.extend(crate::made::put(&p.root, &path, bytes)?);
        files.push(path);
        Ok(())
    };
    if let Some(bytes) = &ebook {
        put(&format!("{stem}.epub"), bytes)?;
    }
    if opts.markdown {
        put(&format!("{stem}.md"), markdown(&book).as_bytes())?;
    }
    let mut notes: Vec<_> = citation_issues.into_iter().map(|i| i.message).collect();
    let mut paperback_document = None;
    let mut paperback_typst = None;
    if opts.paperback {
        let submission = std::mem::replace(&mut book.front, front_pages(p, Edition::Paperback));
        let mut layout = crate::export_print::Layout::from_meta(&p.meta.paperback);
        if let Some(trim) = opts.trim {
            layout.trim = trim;
        }
        let print = crate::export_print::Print {
            layout,
            back: back_pages(p, Edition::Paperback),
            meta: &p.meta.ebook,
        };
        let (docx_bytes, document) = crate::export_print::paperback(&book, &print)?;
        // Named like the manuscript: `Marlowe_The-Salt-Archive_Paperback`.
        let paper = manuscript.replacen("_Manuscript", "_Paperback", 1);
        let docx_path = dir.join(format!("{paper}.docx"));
        kept.extend(crate::made::put(&p.root, &docx_path, &docx_bytes)?);
        files.push(docx_path.clone());
        let pdf_path = docx_path.with_extension("pdf");
        if crate::pdf::has_typst() {
            let face = crate::pdf::face(&print.layout.font);
            if !face.family.eq_ignore_ascii_case(&print.layout.font) {
                notes.push(format!(
                    "the paperback's PDF is set in {}: {} isn't on this computer",
                    face.family, print.layout.font
                ));
            }
            paperback_typst = Some(crate::export_print::typeset(&book, &print, &face)?);
        }
        if opts.paperback_pdf
            && let Some(document) = &paperback_typst
        {
            match crate::pdf::print(document, &book.pictures, &pdf_path) {
                Ok(aside) => {
                    kept.extend(aside);
                    files.push(pdf_path);
                }
                Err(e) => notes.push(format!("couldn't make the paperback's PDF: {e:#}")),
            }
        } else if opts.paperback_pdf {
            if crate::pdf::find().is_some() {
                kept.extend(crate::made::step_aside(&p.root, &pdf_path)?);
            }
            match crate::export_print::to_pdf(&document, &book.pictures, &pdf_path) {
                Ok(pdf) => {
                    kept.extend(pdf.kept);
                    files.push(pdf.file);
                }
                Err(e) => notes.push(format!("{e:#}")),
            }
        } else {
            paperback_document = Some((document, pdf_path));
        }
        book.front = submission;
    }

    Ok(Exported {
        files,
        words: book.words,
        chapters: book.chapters,
        pages: pages(&book),
        tks: book.tks.clone(),
        empty: book.empty,
        kept,
        pdf_error,
        notes,
        manuscript_footnotes: manuscript_docx.as_ref().map_or(0, |(_, count, _)| *count),
        paperback_document,
        mla_document: None,
        manuscript_typst: manuscript_docx.map(|(_, _, typst)| typst),
        paperback_typst,
        pictures: book.pictures.clone(),
    })
}

/// `Marlowe_The-Salt-Archive_Manuscript` — "Lastname_Title", as agents ask,
/// with what a sample holds after it. Safe on every system (names rules).
fn manuscript_stem(b: &Book, some_parts: bool, scope: Scope) -> String {
    let name = crate::names::stem(surname(b.author));
    let title = crate::names::stem(b.name);
    let mut stem = if surname(b.author).is_empty() {
        format!("{title}_Manuscript")
    } else {
        format!("{name}_{title}_Manuscript")
    };
    stem.push_str(&scope_suffix(b, some_parts, scope));
    stem
}

fn scope_suffix(b: &Book, some_parts: bool, scope: Scope) -> String {
    let mut stem = String::new();
    if some_parts {
        let kept: Vec<String> = b
            .pieces
            .iter()
            .filter_map(|p| match p {
                Piece::Part { title, .. } => Some(crate::names::stem(title)),
                _ => None,
            })
            .collect();
        if !kept.is_empty() {
            stem.push('_');
            stem.push_str(&kept.join("_"));
        }
    }
    stem.push_str(&scope.file_suffix());
    stem
}

// ── the book ─────────────────────────────────────────────────────────

/// The manuscript as it will be read: what's in, in order, numbered.
pub(crate) struct Book<'a> {
    /// With book typography, as are the part and chapter titles.
    pub title: Cow<'a, str>,
    /// The title as typed, for the names of the files.
    pub name: &'a str,
    /// The byline.
    pub author: &'a str,
    /// The title page's contact block.
    pub contact: &'a Contact,
    /// How the submission manuscript looks.
    pub look: &'a Manuscript,
    /// Front-matter scenes, which stand in for the generated title page.
    /// Notes are already out of every piece of text in here, and the
    /// typography done.
    pub front: Vec<Cow<'a, str>>,
    /// Words in every compiled scene of the whole book — the title page's
    /// count, whatever part of it this export holds.
    pub total: usize,
    pub pieces: Vec<Piece<'a>>,
    /// The pictures its scenes name, once an export has read them.
    pub pictures: Pictures,
    /// Project indices retained only for this in-memory compiled selection.
    source_indices: Vec<usize>,
    /// Words, chapters and scenes in this export.
    pub words: usize,
    pub chapters: usize,
    pub scenes: usize,
    /// Scenes marked `compile: false`.
    pub skipped: usize,
    /// Scenes, chapters and parts left out for having nothing in them.
    pub empty: usize,
    /// Every TK still in the exported text: "Chapter Two, Gravel: …took the TK…".
    pub tks: Vec<String>,
    /// This export runs to the book's end, so END goes after it. A sample
    /// doesn't say END.
    pub to_the_end: bool,
}

pub(crate) enum Piece<'a> {
    Part {
        title: Cow<'a, str>,
        depth: usize,
    },
    /// `number` is the chapter's place in the whole book, not in this export;
    /// `None` for a chapter that takes no number (a Prologue, an Epilogue).
    Chapter {
        number: Option<usize>,
        title: Cow<'a, str>,
        depth: usize,
        scenes: Vec<Cow<'a, str>>,
    },
    /// A scene sitting outside any chapter.
    Scene(Cow<'a, str>),
}

fn manuscript_roots(p: &Project) -> impl Iterator<Item = usize> + '_ {
    p.manuscript().into_iter()
}

/// The edition an export is for. Front matter in a folder named for one goes
/// only into that one; front matter loose in the section goes into all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Edition {
    Manuscript,
    Paperback,
    Ebook,
}

fn editions(opts: &ExportOptions) -> Vec<Edition> {
    [
        (opts.docx || opts.pdf || opts.markdown, Edition::Manuscript),
        (opts.epub, Edition::Ebook),
        (opts.paperback, Edition::Paperback),
    ]
    .into_iter()
    .filter_map(|(wanted, edition)| wanted.then_some(edition))
    .collect()
}

pub(crate) fn ensure_available(
    p: &Project,
    _parts: Option<&[usize]>,
    editions: &[Edition],
) -> Result<()> {
    use crate::project::Area;
    for n in &p.nodes {
        if n.parked || !n.compile || (n.disk.unavailable.is_none() && !n.read_only) {
            continue;
        }
        let included = match n.area {
            // Even a selection uses the whole manuscript for counts and chapter numbers.
            Area::Manuscript => true,
            Area::FrontMatter | Area::BackMatter => editions.iter().any(|edition| {
                (n.area != Area::BackMatter || *edition != Edition::Manuscript)
                    && edition_of(p, n).is_none_or(|e| e == *edition)
            }),
            _ => false,
        };
        if included {
            let reason = n
                .disk
                .unavailable
                .as_ref()
                .map_or("convert this scene to UTF-8 before exporting", |why| {
                    why.why.as_str()
                });
            bail!(
                "{} can't be read yet: {reason}. Nothing was written.",
                n.path.display()
            );
        }
    }
    Ok(())
}

fn edition_of(p: &Project, n: &Node) -> Option<Edition> {
    let fm = n.area.path(&p.root);
    let first = n.path.strip_prefix(&fm).ok()?.components().next()?;
    let folder = fm.join(first);
    if folder == n.path && n.kind == Kind::Scene {
        return None;
    }
    let name = p
        .nodes
        .iter()
        .find(|m| m.path == folder)
        .map(|m| m.title.to_lowercase())?;
    match name.as_str() {
        "manuscript format" | "manuscript" => Some(Edition::Manuscript),
        "paperback" | "print" => Some(Edition::Paperback),
        "ebook" | "e-book" | "epub" => Some(Edition::Ebook),
        _ => None,
    }
}

/// The front-matter pages that go into `edition`, in order.
pub(crate) fn front_pages(p: &Project, edition: Edition) -> Vec<Cow<'_, str>> {
    let hyphen = p.meta.manuscript.spaced_hyphen;
    p.nodes
        .iter()
        .filter(|n| n.kind == Kind::Scene && n.front_matter && n.compile)
        .filter(|n| edition_of(p, n).is_none_or(|e| e == edition))
        .map(|n| prose(p, &n.body, hyphen))
        .filter(|body| !body.is_empty())
        .collect()
}

/// The back-matter pages that go into `edition`, in order: in a folder named
/// for it, or loose in the section for every reader edition.
pub(crate) fn back_pages(p: &Project, edition: Edition) -> Vec<Cow<'_, str>> {
    let hyphen = p.meta.manuscript.spaced_hyphen;
    p.nodes
        .iter()
        .filter(|n| {
            n.kind == Kind::Scene && n.area == crate::project::Area::BackMatter && n.compile
        })
        .filter(|n| edition_of(p, n).is_none_or(|e| e == edition))
        .map(|n| prose(p, &n.body, hyphen))
        .filter(|body| !body.is_empty())
        .collect()
}

/// What kind of picture a file is, by how it starts. An EPUB may hold a JPEG
/// or a PNG as its cover; e-readers reject one with anything else in it.
fn picture_kind(start: &[u8]) -> Option<&'static str> {
    if start.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpeg")
    } else if start.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else {
        None
    }
}

/// The first bytes of a file, without reading all of a large one.
fn start_of(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut start = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(16)
        .read_to_end(&mut start)
        .ok()?;
    Some(start)
}

/// Where an ebook's cover may be: the file `named` in the settings, then a
/// `cover.jpg` / `cover.png` in the book's folder or its Ebook front matter.
fn cover_places(p: &Project, named: &str) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let named = named.trim();
    if !named.is_empty() {
        candidates.push(p.root.join(named));
    }
    let fm = crate::project::Area::FrontMatter.path(&p.root);
    let ebook_dirs = p.nodes.iter().filter(|n| {
        n.kind == Kind::Container
            && n.path.parent() == Some(fm.as_path())
            && matches!(n.title.to_lowercase().as_str(), "ebook" | "e-book" | "epub")
    });
    let dirs: Vec<PathBuf> = std::iter::once(p.root.clone())
        .chain(ebook_dirs.map(|n| n.path.clone()))
        .collect();
    for d in dirs {
        for name in [
            "cover.jpg",
            "cover.jpeg",
            "cover.png",
            "Cover.jpg",
            "Cover.jpeg",
            "Cover.png",
        ] {
            candidates.push(d.join(name));
        }
    }
    candidates
}

/// The ebook's cover. Only a real JPEG or PNG counts.
pub(crate) fn find_cover(p: &Project) -> Option<(&'static str, Vec<u8>)> {
    cover_places(p, &p.meta.ebook.cover)
        .into_iter()
        .find_map(|path| {
            let bytes = std::fs::read(&path).ok()?;
            Some((picture_kind(&bytes)?, bytes))
        })
}

/// Which file would be the cover, with `named` as `[ebook] cover`.
pub fn cover_file(p: &Project, named: &str) -> Option<PathBuf> {
    cover_places(p, named)
        .into_iter()
        .find(|path| is_cover(path))
}

/// Whether a file is a picture an ebook can have as its cover.
pub fn is_cover(path: &Path) -> bool {
    start_of(path).is_some_and(|s| picture_kind(&s).is_some())
}

/// What `[ebook] cover` should say for the picture at `from`. One that's
/// outside the book is copied in beside the scenes, so the book keeps its
/// cover when it's moved, synced or backed up. Nothing is ever overwritten:
/// with another cover there already, the new one gets a name of its own.
pub fn bring_cover(root: &Path, from: &Path) -> Result<String> {
    use std::io::Read;
    if let Some(inside) = crate::pictures::relative_file(root, from) {
        return Ok(inside);
    }
    let bytes = crate::atomic::read_ordinary(from)
        .with_context(|| format!("couldn't read {}", from.display()))?;
    let ext = match picture_kind(&bytes) {
        Some("jpeg") => "jpg",
        Some(kind) => kind,
        None => anyhow::bail!(
            "{} isn't a JPEG or a PNG",
            from.file_name().unwrap_or_default().to_string_lossy()
        ),
    };
    for n in 1.. {
        #[cfg(test)]
        tests::COVER_NAMES.with(|try_name| {
            if let Some(visit) = try_name.get() {
                visit(n);
            }
        });
        let name = match n {
            1 => format!("cover.{ext}"),
            n => format!("cover-{n}.{ext}"),
        };
        let to = root.join(&name);
        match std::fs::symlink_metadata(&to) {
            Ok(m) if m.is_file() && m.len() == bytes.len() as u64 => {
                if crate::atomic::open_ordinary(&to, false).is_ok_and(|file| {
                    let mut there = Vec::new();
                    file.take(m.len() + 1).read_to_end(&mut there).is_ok() && there == bytes
                }) {
                    return Ok(name);
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && crate::pictures::put_new(&to, &bytes)? =>
            {
                return Ok(name);
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            // Taken, by another picture or by a concurrent publication.
            _ => {}
        }
    }
    unreachable!("there's always a next number")
}

/// A scene's text as it goes into the book: `%% notes %%` out, TKs kept
/// (see [`Book::tks`]), links as the words a reader sees, trimmed, and book
/// typography done. Footnoted source retains its syntax until the publishing
/// adapters typeset parsed text runs.
fn printable<'t>(p: &Project, body: &'t str) -> Cow<'t, str> {
    let noted = notes::strip_notes(body);
    match noted {
        Cow::Borrowed(b) => match without_links(b, |target| codex::link_name(p, target)) {
            Cow::Borrowed(b) => Cow::Borrowed(trimmed(b)),
            Cow::Owned(o) => Cow::Owned(trimmed(&o).to_string()),
        },
        Cow::Owned(o) => {
            let linked = without_links(&o, |target| codex::link_name(p, target));
            Cow::Owned(trimmed(&linked).to_string())
        }
    }
}

/// `text` without the spaces and empty lines around it. A number or a dot
/// behind a space is no sign of a list, and a backslash there goes on in the
/// next line, so there one space stays.
fn trimmed(text: &str) -> &str {
    use crate::clean::{Block, Scan};
    let text = text.trim_end();
    let words = text.trim_start();
    let start = text.len() - words.len();
    let space = text[..start].chars().next_back().filter(|&c| c != '\n');
    match Scan::default().kind(words).0 {
        Block::Number(_) | Block::Bullet => &text[start - space.map_or(0, char::len_utf8)..],
        _ if words.starts_with("\\\n") => &text[start - space.map_or(0, char::len_utf8)..],
        _ => words,
    }
}

pub(crate) fn prose<'t>(p: &Project, body: &'t str, hyphen: typeset::SpacedHyphen) -> Cow<'t, str> {
    let trimmed = printable(p, body);
    let trimmed = match continuation_words(&trimmed) {
        Some(words) => Cow::Owned(words),
        None => trimmed,
    };
    // Footnote labels, link targets and table delimiters must reach the
    // Markdown parser intact. Publishing adapters typeset parsed prose runs;
    // Markdown preserves this source; every rich format sets real notes.
    if trimmed.contains("[^") {
        if trimmed.len() > 2 * 1024 * 1024 {
            return trimmed; // The bounded Word adapter will refuse it.
        }
        let notes = crate::footnotes::analyze_footnotes(&trimmed);
        if !notes.references.is_empty() || !notes.definitions.is_empty() {
            return trimmed;
        }
    }
    let typeset = match book_typography(&trimmed, hyphen) {
        Cow::Owned(o) => Some(o),
        Cow::Borrowed(_) => None,
    };
    match typeset {
        Some(o) => Cow::Owned(o),
        None => trimmed,
    }
}

/// An export sets alignment once per paragraph. Read later side signs
/// as formatting too, so they never become words in a continuation.
fn continuation_words(body: &str) -> Option<String> {
    if !body.contains("\\\n") || !body.contains("\n{.") {
        return None;
    }
    let lines: Vec<_> = body.split('\n').collect();
    let at = crate::clean::paragraphs(&lines);
    let mut changed = false;
    let words: Vec<_> = lines
        .into_iter()
        .zip(at)
        .map(|(line, at)| {
            if !at.source && at.scan.is_continued() {
                let (side, words) = Side::of(line);
                changed |= side != Side::Left;
                words
            } else {
                line
            }
        })
        .collect();
    changed.then(|| words.join("\n"))
}

/// Curly quotes, dashes and ellipses in a scene's text.
pub(crate) fn book_typography(text: &str, hyphen: typeset::SpacedHyphen) -> Cow<'_, str> {
    // A picture's line has the name of a file in it.
    let as_typed = |l: &str| is_scene_break(l) || (l.contains("![") && alone(l).is_some());
    typeset::body(text, hyphen, as_typed)
}

/// Chapter folders named for what they are take no number and keep their own
/// heading: "Prologue", "Epilogue: After", "Interlude".
const UNNUMBERED: [&str; 12] = [
    "prologue",
    "epilogue",
    "interlude",
    "prelude",
    "foreword",
    "preface",
    "introduction",
    "afterword",
    "coda",
    "postscript",
    "intermission",
    "entr'acte",
];

pub(crate) fn is_unnumbered(title: &str) -> bool {
    let first = title
        .trim()
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '.' | '—' | '–' | '-'))
        .next()
        .unwrap_or("")
        .to_lowercase();
    UNNUMBERED.contains(&first.as_str())
}

/// A chapter's heading, and the line under it if there is one, in `style`.
/// "Chapter Two" over "The Lamp"; a Prologue is headed by its own title.
pub(crate) fn chapter_heading(
    number: Option<usize>,
    title: &str,
    style: ChapterHeading,
) -> (String, Option<String>) {
    let name = chapter_name(title).map(str::to_string);
    let Some(n) = number else {
        return (title.trim().to_string(), None);
    };
    match style {
        ChapterHeading::Words => (numbered("Chapter", n), name),
        ChapterHeading::Caps => (format!("CHAPTER {}", spell(n)), name),
        ChapterHeading::Digits => (format!("Chapter {n}"), name),
        ChapterHeading::Number => (n.to_string(), name),
        ChapterHeading::Title => match name {
            Some(name) => (name, None),
            None => (numbered("Chapter", n), None),
        },
    }
}

/// One chapter's scenes as the walk finds them, with their words.
struct Found<'a> {
    number: Option<usize>,
    title: &'a str,
    depth: usize,
    /// Text, words, and the scene's node.
    scenes: Vec<(Cow<'a, str>, usize, usize)>,
}

enum Item<'a> {
    Part { title: &'a str, depth: usize },
    Chapter(Found<'a>),
    Scene(Cow<'a, str>, usize, usize),
}

/// Walk the manuscript. With `parts`, only those top-level parts are kept,
/// and with a `scope`, only that sample of them — but every chapter is still
/// counted, so the kept ones keep their numbers, and the title page's count
/// is still the whole book's.
pub(crate) fn book<'a>(p: &'a Project, parts: Option<&[usize]>, scope: Scope) -> Result<Book<'a>> {
    let noun = p.meta.part_noun();
    if let Some(chosen) = parts {
        if chosen.is_empty() {
            bail!("choose at least one {noun} to export");
        }
        let known = self::parts(p);
        for &i in chosen {
            if !known.iter().any(|&(k, _)| k == i) {
                bail!("that is not one of the project's {noun}s");
            }
        }
    }
    match scope {
        Scope::Chapters { from, to } if from == 0 || to < from => {
            bail!("chapters are counted from 1. Give a range like 1-3")
        }
        Scope::Words(0) => bail!("give a number of words for the sample"),
        _ => {}
    }

    let m = &p.meta;
    let title = m.title.trim();
    let name = if title.is_empty() { "Untitled" } else { title };
    let mut b = Book {
        title: typeset::line(name, m.manuscript.spaced_hyphen),
        name,
        author: m.author.trim(),
        contact: &m.contact,
        look: &m.manuscript,
        front: front_pages(p, Edition::Manuscript),
        total: 0,
        pieces: Vec::new(),
        pictures: Pictures::default(),
        source_indices: Vec::new(),
        words: 0,
        chapters: 0,
        scenes: 0,
        skipped: 0,
        empty: 0,
        tks: Vec::new(),
        to_the_end: scope == Scope::Whole
            && parts.is_none_or(|chosen| {
                self::parts(p)
                    .last()
                    .is_none_or(|(last, _)| chosen.contains(last))
            }),
    };

    let mut items = Vec::new();
    let mut number = 0usize;
    for r in manuscript_roots(p) {
        let keep = parts.is_none_or(|chosen| chosen.contains(&r));
        gather(p, r, keep, &mut number, &mut b, &mut items);
    }
    let items = sample(items, scope);
    finish(p, &mut b, items);
    Ok(b)
}

fn gather<'a>(
    p: &'a Project,
    idx: usize,
    keep: bool,
    number: &mut usize,
    b: &mut Book<'a>,
    out: &mut Vec<Item<'a>>,
) {
    let n = &p.nodes[idx];
    let hyphen = p.meta.manuscript.spaced_hyphen;
    match section_of(p, idx) {
        Section::Part => {
            if keep {
                out.push(Item::Part {
                    title: &n.title,
                    depth: n.depth.saturating_sub(1),
                });
            }
            for &c in &n.children {
                gather(p, c, keep, number, b, out);
            }
        }
        Section::Chapter => {
            let mut scenes = Vec::new();
            for &c in &n.children {
                let s = &p.nodes[c];
                if s.kind != Kind::Scene {
                    continue;
                }
                if !s.compile {
                    if keep {
                        b.skipped += 1;
                    }
                    continue;
                }
                let text = prose(p, &s.body, hyphen);
                if text.is_empty() {
                    if keep {
                        b.empty += 1;
                    }
                    continue;
                }
                b.total += s.words();
                scenes.push((text, s.words(), c));
            }
            // A chapter with nothing written in it isn't in the book, and
            // doesn't take a number.
            if scenes.is_empty() {
                if keep {
                    b.empty += 1;
                }
                return;
            }
            let chapter_no = if is_unnumbered(&n.title) {
                None
            } else {
                *number += 1;
                Some(*number)
            };
            if !keep {
                return;
            }
            out.push(Item::Chapter(Found {
                number: chapter_no,
                title: &n.title,
                depth: n.depth.saturating_sub(1),
                scenes,
            }));
        }
        Section::Scene => {
            if !n.compile {
                if keep {
                    b.skipped += 1;
                }
                return;
            }
            let text = prose(p, &n.body, hyphen);
            if text.is_empty() {
                if keep {
                    b.empty += 1;
                }
                return;
            }
            b.total += n.words();
            if keep {
                out.push(Item::Scene(text, n.words(), idx));
            }
        }
    }
}

/// Where each TK in scene `idx` is, for the warning before export.
fn note_tks(p: &Project, idx: usize, number: Option<usize>, chapter: &str, b: &mut Book) {
    let s = &p.nodes[idx];
    let lines: Vec<&str> = s.body.lines().collect();
    // Which TK this is on its line: the first, the second…
    let mut on_line = (usize::MAX, 0usize);
    for m in notes::marks(&s.body) {
        if m.kind != notes::MarkKind::Tk {
            continue;
        }
        on_line = if on_line.0 == m.line {
            (m.line, on_line.1 + 1)
        } else {
            (m.line, 0)
        };
        let place = match (number, chapter.is_empty()) {
            (Some(n), _) => format!("{}, {}", numbered("Chapter", n), s.title),
            (None, false) => format!("{chapter}, {}", s.title),
            (None, true) => s.title.clone(),
        };
        let seen = lines
            .get(m.line)
            .map(|l| around_tk(l, on_line.1))
            .unwrap_or(m.snippet);
        b.tks.push(format!("{place}: {seen}"));
    }
}

/// The words either side of the `nth` TK on `line`, notes left out: "…a
/// drawer slid shut. She took the TK from her coat."
fn around_tk(line: &str, nth: usize) -> String {
    const SIDE: usize = 5;
    let clean = notes::strip_notes(line);
    let words: Vec<&str> = clean.split_whitespace().collect();
    let is_tk = |w: &str| {
        let core = w.trim_matches(|c: char| !c.is_alphanumeric());
        !core.is_empty() && core.len() % 2 == 0 && core.as_bytes().chunks(2).all(|p| p == b"TK")
    };
    let at = words
        .iter()
        .enumerate()
        .filter(|(_, w)| is_tk(w))
        .nth(nth)
        .map_or(0, |(i, _)| i);
    let (from, to) = (at.saturating_sub(SIDE), (at + SIDE + 1).min(words.len()));
    format!(
        "{}{}{}",
        if from > 0 { "…" } else { "" },
        words[from..to].join(" "),
        if to < words.len() { "…" } else { "" }
    )
}

/// Only the sample `scope` asks for.
fn sample(items: Vec<Item<'_>>, scope: Scope) -> Vec<Item<'_>> {
    match scope {
        Scope::Whole => items,
        Scope::Chapters { from, to } => {
            // An unnumbered chapter goes with the numbered one after it, or,
            // at the very end, with the last.
            let next_numbers: Vec<Option<usize>> = (0..items.len())
                .map(|i| {
                    items[i..].iter().find_map(|it| match it {
                        Item::Chapter(c) => c.number,
                        _ => None,
                    })
                })
                .collect();
            let last = items
                .iter()
                .filter_map(|it| match it {
                    Item::Chapter(c) => c.number,
                    _ => None,
                })
                .max()
                .unwrap_or(0);
            items
                .into_iter()
                .zip(next_numbers)
                .filter(|(it, next)| match it {
                    Item::Part { .. } => true,
                    Item::Chapter(c) => match c.number {
                        Some(n) => (from..=to).contains(&n),
                        None => match next {
                            Some(n) => (from..=to).contains(n),
                            None => to >= last,
                        },
                    },
                    Item::Scene(..) => match next {
                        Some(n) => (from..=to).contains(n),
                        None => to >= last,
                    },
                })
                .map(|(it, _)| it)
                .collect()
        }
        Scope::Words(limit) => {
            let mut words = 0;
            let mut out = Vec::new();
            for it in items {
                if words >= limit {
                    break;
                }
                match it {
                    Item::Part { .. } => out.push(it),
                    Item::Scene(text, n, idx) => {
                        words += n;
                        out.push(Item::Scene(text, n, idx));
                    }
                    Item::Chapter(mut c) => {
                        let mut kept = Vec::new();
                        for (text, n, idx) in c.scenes.drain(..) {
                            if words >= limit {
                                break;
                            }
                            words += n;
                            kept.push((text, n, idx));
                        }
                        c.scenes = kept;
                        out.push(Item::Chapter(c));
                    }
                }
            }
            out
        }
    }
}

/// The kept items as the book's pieces, counted; a part left with nothing in
/// it goes too.
fn finish<'a>(p: &'a Project, b: &mut Book<'a>, items: Vec<Item<'a>>) {
    let hyphen = p.meta.manuscript.spaced_hyphen;
    let has_content_after = |i: usize| {
        items[i + 1..]
            .iter()
            .take_while(|it| !matches!(it, Item::Part { .. }))
            .any(|it| matches!(it, Item::Chapter(_) | Item::Scene(..)))
    };
    let keep: Vec<bool> = (0..items.len())
        .map(|i| !matches!(items[i], Item::Part { .. }) || has_content_after(i))
        .collect();
    for (it, keep) in items.into_iter().zip(keep) {
        if !keep {
            b.empty += 1;
            continue;
        }
        match it {
            Item::Part { title, depth } => b.pieces.push(Piece::Part {
                title: typeset::line(title, hyphen),
                depth,
            }),
            Item::Chapter(c) => {
                b.chapters += 1;
                b.scenes += c.scenes.len();
                b.words += c.scenes.iter().map(|(_, n, _)| n).sum::<usize>();
                for &(_, _, idx) in &c.scenes {
                    b.source_indices.push(idx);
                    note_tks(p, idx, c.number, c.title, b);
                }
                b.pieces.push(Piece::Chapter {
                    number: c.number,
                    title: typeset::line(c.title, hyphen),
                    depth: c.depth,
                    scenes: c.scenes.into_iter().map(|(t, _, _)| t).collect(),
                });
            }
            Item::Scene(text, n, idx) => {
                b.source_indices.push(idx);
                note_tks(p, idx, None, "", b);
                b.scenes += 1;
                b.words += n;
                b.pieces.push(Piece::Scene(text));
            }
        }
    }
}

fn pages(b: &Book) -> usize {
    let opening = b.front.len().max(1);
    let parts = b
        .pieces
        .iter()
        .filter(|p| matches!(p, Piece::Part { .. }))
        .count();
    opening + b.words.div_ceil(WORDS_PER_PAGE) + b.chapters + parts
}

/// "The Archive" makes `the-archive` — the name every export file shares.
pub(crate) fn slug(title: &str) -> String {
    let mut slug = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        "book".into()
    } else {
        slug.to_string()
    }
}

/// What a chapter heading adds under "Chapter One": the folder's own title —
/// unless that title is only the chapter's number again. "Chapter Two: The
/// Lamp" gives "The Lamp"; "Chapter Two", "Chapter 2" and "Chapter II" give
/// nothing.
pub(crate) fn chapter_name(title: &str) -> Option<&str> {
    let t = title.trim();
    let word = "chapter";
    let is_chapter = t.len() >= word.len()
        && t.as_bytes()[..word.len()].eq_ignore_ascii_case(word.as_bytes())
        && t[word.len()..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace);
    if !is_chapter {
        return (!t.is_empty()).then_some(t);
    }
    let rest = t[word.len()..].trim_start();
    let n = number_len(rest);
    if n == 0 && !rest.is_empty() {
        return Some(t);
    }
    let name = rest[n..].trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, ':' | '.' | '-' | '–' | '—')
    });
    (!name.is_empty()).then_some(name)
}

/// Length in bytes of the number `s` starts with — digits, a spelled-out
/// number, or a Roman numeral — or 0 if it doesn't start with one.
fn number_len(s: &str) -> usize {
    let ends_word = |n: usize| !s[n..].chars().next().is_some_and(char::is_alphanumeric);

    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 && ends_word(digits) {
        return digits;
    }

    let mut best = 0;
    for k in 0..100 {
        let spelled = spell(k);
        for form in [spelled.clone(), spelled.replace('-', " ")] {
            let n = form.len();
            if n > best
                && s.len() >= n
                && s.as_bytes()[..n].eq_ignore_ascii_case(form.as_bytes())
                && ends_word(n)
            {
                best = n;
            }
        }
    }
    if best > 0 {
        return best;
    }

    let roman = s.bytes().take_while(|b| b"ivxlcIVXLC".contains(b)).count();
    if roman > 0
        && ends_word(roman)
        && (1..400).any(|k| to_roman(k).eq_ignore_ascii_case(&s[..roman]))
    {
        return roman;
    }
    0
}

pub(crate) fn to_roman(mut n: usize) -> String {
    const NUMERALS: [(usize, &str); 9] = [
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, numeral) in NUMERALS {
        while n >= value {
            out.push_str(numeral);
            n -= value;
        }
    }
    out
}

/// The running header's name: the author's surname, passing over "Jr." and
/// the like.
fn surname(author: &str) -> &str {
    const SUFFIXES: [&str; 7] = ["jr", "sr", "ii", "iii", "iv", "phd", "md"];
    let words: Vec<&str> = author
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| c == ',' || c == '.'))
        .filter(|w| !w.is_empty())
        .collect();
    words
        .iter()
        .rev()
        .find(|w| !SUFFIXES.contains(&w.to_lowercase().as_str()))
        .or(words.last())
        .copied()
        .unwrap_or("")
}

/// The running header's title word: the first that isn't an article or a
/// little joining word, in capitals.
fn keyword(title: &str) -> String {
    const SMALL: [&str; 13] = [
        "a", "an", "the", "of", "and", "or", "in", "on", "at", "to", "for", "by", "with",
    ];
    let words: Vec<&str> = title
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    words
        .iter()
        .find(|w| !SMALL.contains(&w.to_lowercase().as_str()))
        .or(words.first())
        .map(|w| w.to_uppercase())
        .unwrap_or_else(|| "UNTITLED".into())
}

/// `Quill / ARCHIVE / ` — the page number follows. The keyword is the
/// manuscript setting's, or the title's first real word.
fn header_text(b: &Book) -> String {
    let name = surname(b.author);
    let set = b.look.header_keyword.trim();
    let key = if set.is_empty() {
        keyword(&b.title)
    } else {
        set.to_string()
    };
    if name.is_empty() {
        format!("{key} / ")
    } else {
        format!("{name} / {key} / ")
    }
}

// ── Markdown, the text inside every format ───────────────────────────

/// A scene body, line by line. The editor keeps one paragraph to a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Block<'a> {
    Para(&'a str),
    Heading(&'a str),
    Break,
    /// Lines set in from the margins, one under the other: a letter, a poem.
    /// An empty one is the gap between two verses.
    Quote(Vec<&'a str>),
    /// One of a list, after its dot or its number.
    Item(&'a str, &'a str),
    /// In the middle of the page, or on the right. An empty one is the gap
    /// between two verses.
    Set(Side, &'a str),
    /// A picture, and its line as it was typed.
    Picture(Alone<'a>, &'a str),
}

/// The side a paragraph keeps to, its place in a list, and its words.
fn signs(text: &str, kind: (crate::clean::Block, usize)) -> (Side, Option<&str>, &str) {
    use crate::clean::Block as Sign;
    let (side, text) = Side::of(text);
    match kind {
        (Sign::Bullet | Sign::Number(_), n)
            if text.get(n..).is_some_and(|words| !words.trim().is_empty()) =>
        {
            (side, Some(text[..n].trim_end()), &text[n..])
        }
        (Sign::Quote | Sign::Heading(_), n) if side != Side::Left => (side, None, &text[n..]),
        _ => (side, None, text),
    }
}

/// Is a line the sign of a side, and no words? It says nothing.
fn side_alone(line: &str) -> bool {
    [Side::Centre, Side::Right]
        .iter()
        .any(|side| line == side.sign().trim_end())
}

/// The sign was read before trimming, so `# ` is still a heading rather
/// than a scene break. An aligned quotation can also end with just its sign.
fn empty_sign(line: &str, (kind, sign): (crate::clean::Block, usize)) -> bool {
    use crate::clean::Block as Sign;
    let (side, words) = Side::of(line);
    (matches!(kind, Sign::Heading(_)) || (kind == Sign::Quote && side != Side::Left))
        && words.get(sign..).is_none_or(|s| s.trim().is_empty())
}

/// The first paragraph of `text`, and what comes after it. That is a line,
/// and the next one too where it goes on, as on the page.
fn paragraph<'a>(text: &'a str, mut at: crate::clean::At, source: &[bool]) -> (&'a str, &'a str) {
    let line = |from: usize| text[from..].find('\n').map_or(text.len(), |n| from + n);
    let (mut start, mut end) = (0, line(0));
    for next in 1.. {
        at.scan = at.after(&text[start..end]);
        if !at.scan.is_continued() {
            break;
        }
        at.source = source.get(next).is_some_and(|&source| source);
        let next = line((end + 1).min(text.len()));
        if end == text.len() || text[end + 1..next].trim().is_empty() {
            // Nothing comes after it, so it says nothing.
            let words = text[..end].trim();
            return (words[..words.len() - 1].trim_end(), &text[end..]);
        }
        (start, end) = (end + 1, next);
    }
    (text[..end].trim(), &text[end..])
}

pub(crate) fn blocks(body: &str) -> Vec<Block<'_>> {
    blocks_in(body, &mut crate::clean::Scan::default())
}

fn blocks_in<'a>(body: &'a str, scan: &mut crate::clean::Scan) -> Vec<Block<'a>> {
    let lines: Vec<_> = body.split('\n').collect();
    let source = crate::clean::source_lines(&lines);
    let mut y = 0;
    let mut out: Vec<Block> = Vec::new();
    // Whether an empty line stands above this one.
    let mut gap = false;
    let mut rest = body;
    let mut code = ["```", "~~~"]
        .iter()
        .any(|fence| body.contains(fence))
        .then(|| footnote_source::in_code(body, false));
    // Whether this line is in a box of code, and not in one that is quoted.
    let mut boxed = false;
    while !rest.is_empty() {
        let offset = body.len() - rest.trim_start_matches([' ', '\t']).len();
        let coded = code.as_mut().is_some_and(|inside| inside(offset));
        boxed = coded && (boxed || ["```", "~~~"].iter().any(|f| body[offset..].starts_with(f)));
        let at = crate::clean::At {
            scan: *scan,
            source: source[y],
            ..Default::default()
        };
        let (l, after) = if coded {
            let end = rest.find('\n').unwrap_or(rest.len());
            (rest[..end].trim(), &rest[end..])
        } else {
            paragraph(rest, at, &source[y..])
        };
        let kind = at.kind(lines[y]);
        let count = rest[..rest.len() - after.len()]
            .bytes()
            .filter(|&b| b == b'\n')
            .count()
            + 1;
        for (line, &source) in lines[y..y + count].iter().zip(&source[y..]) {
            *scan = crate::clean::At {
                scan: *scan,
                source,
                ..Default::default()
            }
            .after(line);
        }
        y += count;
        rest = after.strip_prefix('\n').unwrap_or(after);
        if l.is_empty() || !boxed && (side_alone(l) || empty_sign(l, kind)) {
            gap = true;
            continue;
        }
        if boxed {
            gap = false;
            out.push(Block::Para(l));
            continue;
        }
        let (side, mark, words) = signs(l, kind);
        let block = if let Some(found) = alone(words) {
            if coded {
                Block::Para(l)
            } else {
                Block::Picture(found, l)
            }
        } else if side != Side::Left {
            let verse = l[side.sign().len()..].starts_with('>');
            if words.trim().is_empty() {
                gap = true;
                continue;
            }
            if is_scene_break(words) {
                Block::Break
            } else if let Some(text) = heading(&l[side.sign().len()..]) {
                Block::Heading(text)
            } else {
                if verse && gap && matches!(out.last(), Some(Block::Set(s, _)) if *s == side) {
                    out.push(Block::Set(side, ""));
                }
                Block::Set(
                    side,
                    l[l.len() - words.len() - mark.map_or(0, |m| m.len() + 1)..].trim(),
                )
            }
        } else if let Some(mark) = mark {
            Block::Item(mark, words.trim())
        } else if is_scene_break(l) {
            Block::Break
        } else if let Some(text) = heading(l) {
            if text.is_empty() {
                continue;
            }
            Block::Heading(text)
        } else if l.starts_with('>') {
            let said = l.trim_start_matches(|c: char| c == '>' || c.is_whitespace());
            let said = heading(said).filter(|_| !coded).unwrap_or(said);
            match out.last_mut() {
                _ if said.is_empty() => {
                    gap = true;
                    continue;
                }
                Some(Block::Quote(lines)) => {
                    if gap {
                        lines.push("");
                    }
                    lines.push(said);
                    gap = false;
                    continue;
                }
                _ => Block::Quote(vec![said]),
            }
        } else {
            Block::Para(l)
        };
        gap = false;
        out.push(block);
    }
    out
}

pub(crate) fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            // Old text files have these between words, for a new line or page.
            '\u{b}' | '\u{c}' => out.push(' '),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Protect a decimal prefix in prose from a Markdown parser. Markdown
/// accepts both dotted and parenthesized numbers, even in a quotation.
fn md_number_escape(text: &str) -> Option<usize> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let rest = text.get(digits..)?.strip_prefix(['.', ')'])?;
    (digits > 0 && (rest.is_empty() || rest.starts_with([' ', '\t']))).then_some(digits)
}

/// Is there a number, like that of an item, between the last line's start and here?
fn behind_a_number(before: &str) -> bool {
    let line = before.rsplit('\n').next().unwrap_or_default();
    md_number_escape(line.trim_start_matches(['>', ' ', '\t'])).is_some()
}

/// The words of a heading. One number sign at their end is one of them, as in
/// `Apartment #`. More are the end of a heading somebody wrote as Markdown.
fn heading(line: &str) -> Option<&str> {
    let (_, sign) = heading_sign(line)?;
    let words = line[sign..].trim();
    match footnote_source::closing_sign(words) {
        Some(_) => Some(words),
        None => crate::prose::heading(line).map(|(_, words)| words),
    }
}

/// A heading as Markdown has it, on one line. Number signs at its end would
/// only close it there.
fn md_heading(text: &str) -> String {
    let rows = text.split('\n').map(|row| {
        let on = crate::clean::goes_on(row, true);
        row[..row.len() - usize::from(on)].trim()
    });
    let line = rows.collect::<Vec<_>>().join(" ");
    let mut line =
        footnote_source::literal_marks(&line, crate::clean::At::for_words(), false, false);
    if let Some(at) = footnote_source::closing_sign(&line) {
        line.insert(at, '\\');
    }
    format!("### {line}")
}

fn md_literal_starts(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // Whether one of its marks could belong to another line's.
    let marked = |line: &str| line.contains(['*', '`']);
    let more = text.split('\n').filter(|line| marked(line)).count() > 1;
    for (i, line) in text.split('\n').enumerate() {
        // Other programs read more stars as italics than the page does.
        let words = crate::clean::At::for_words();
        let line = &footnote_source::literal_marks(line, words, more, false);
        if i > 0 {
            out.push('\n');
        }
        let words = line.trim_start();
        let fence = crate::clean::fence(words) > 0 || words.starts_with("~~~");
        if let Some(at) = md_number_escape(words).or_else(|| fence.then_some(0)) {
            let at = line.len() - words.len() + at;
            out.push_str(&line[..at]);
            out.push('\\');
            out.push_str(&line[at..]);
        } else {
            out.push_str(line);
        }
    }
    out
}

// ── Shunn Markdown ───────────────────────────────────────────────────

/// A scene's text with a blank line between its paragraphs. In a scene one
/// line is one paragraph; Markdown needs a blank line to see that, and joins
/// lines without one. The lines of a poem stay together: two spaces at the
/// end of one say that the next is a line of its own. A scene break inside it
/// is the same `#` as the one between two scenes, and a heading stands below
/// the one of its chapter.
///
/// Items of one list stand line under line. Markdown has no way of its own to
/// put words in the middle, so HTML does.
fn md_paragraphs(s: &str, pictures: &Pictures) -> String {
    use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

    let source = footnote_source::literal_unclosed_fences(s);
    let s = source.as_ref();
    let quoted = |lines: Vec<&str>| {
        let mut out = String::new();
        for (i, line) in lines.iter().enumerate() {
            out.push_str(if line.is_empty() { ">" } else { "> " });
            out.push_str(&match alone(line) {
                // The Markdown file is in a folder of its own.
                Some(found) => crate::pictures::line(found.words, &format!("../{}", found.file)),
                None => md_literal_starts(line),
            });
            out.push_str(match lines.get(i + 1) {
                None => "",
                Some(next) if line.is_empty() || next.is_empty() => "\n",
                Some(_) => "  \n",
            });
        }
        out
    };
    let written = |text, scan: &mut crate::clean::Scan| {
        let mut out: Vec<String> = Vec::new();
        let blocks = blocks_in(text, scan);
        let mut above: Option<&Block> = None;
        let mut alternate = false;
        for (i, block) in blocks.iter().enumerate() {
            let said = match block {
                Block::Break => "\\#".into(),
                Block::Heading(text) => md_heading(text),
                Block::Para(text) => md_literal_starts(text),
                // The Markdown file is in a folder of its own.
                Block::Picture(found, _) if pictures.find(found.file).is_some() => {
                    let up = format!("../{}", found.file);
                    crate::pictures::line(&pictures.words(found.words), &up)
                }
                Block::Picture(_, typed) => typed.to_string(),
                Block::Quote(lines) => quoted(lines.clone()),
                Block::Item(mark, text) => {
                    if *mark == "•" {
                        format!("- {}", md_literal_starts(text))
                    } else {
                        if !matches!(above, Some(Block::Item(last, _)) if last.ends_with('.')) {
                            alternate = false;
                        } else if *mark == "1." {
                            alternate = !alternate;
                        }
                        let digits = mark.trim_end_matches('.');
                        let stop = if alternate { ')' } else { '.' };
                        format!("{digits}{stop} {}", md_literal_starts(text))
                    }
                }
                Block::Set(side, text) => {
                    let more = |b: Option<&Block>| matches!(b, Some(Block::Set(s, _)) if s == side);
                    let mut said = String::new();
                    if !more(above) {
                        let side = if *side == Side::Right {
                            "right"
                        } else {
                            "center"
                        };
                        let _ = write!(said, "<div align=\"{side}\">\n\n");
                    }
                    if text.is_empty() {
                        said.push_str("&nbsp;");
                    } else {
                        said.push_str(&md_literal_starts(text));
                    }
                    if !more(blocks.get(i + 1)) {
                        said.push_str("\n\n</div>");
                    }
                    said
                }
            };
            match (above, block, out.last_mut()) {
                (Some(Block::Item(a, _)), Block::Item(b, _), Some(list))
                    if *b != "1." && (*a == "•") == (*b == "•") =>
                {
                    let _ = write!(list, "\n{said}");
                }
                _ => out.push(said),
            }
            above = Some(block);
        }
        out
    };

    // A newline inside one of these is part of its source. A quotation isn't one of them: each of its
    // lines is a line of the writer's. A line that only starts with spaces is no code either.
    let mut in_quote = 0;
    let mut quote = 0..0;
    let kept = Parser::new_ext(s, Options::ENABLE_FOOTNOTES | Options::ENABLE_TABLES)
        .into_offset_iter()
        .filter_map(move |(event, range)| match event {
            Event::Start(Tag::BlockQuote(_)) => {
                if in_quote == 0 {
                    quote = range;
                }
                in_quote += 1;
                None
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                in_quote -= 1;
                None
            }
            // Behind a number a star or a tag is only a word, like the number.
            Event::Start(Tag::List(None) | Tag::HtmlBlock)
                if behind_a_number(&s[..range.start]) =>
            {
                None
            }
            Event::Start(
                Tag::List(None) | Tag::Table(_) | Tag::HtmlBlock | Tag::FootnoteDefinition(_),
            ) if in_quote > 0 => Some(quote.clone()),
            // Its lines are paragraphs, like all others. Where one is set in
            // from the margin, the writer means Markdown.
            Event::Start(Tag::List(None))
                if !s[range.clone()].lines().any(|l| l.starts_with([' ', '\t'])) =>
            {
                None
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))) if in_quote > 0 => {
                let start = s[..range.start].rfind('\n').map_or(0, |n| n + 1);
                Some(start..range.end)
            }
            Event::Start(
                Tag::CodeBlock(CodeBlockKind::Fenced(_))
                | Tag::HtmlBlock
                | Tag::FootnoteDefinition(_)
                | Tag::List(None)
                | Tag::Table(_),
            ) if in_quote == 0 => Some(range),
            _ => None,
        });
    let mut paragraphs = Vec::new();
    let mut end = 0;
    let mut scan = crate::clean::Scan::default();
    for block in kept.chain(std::iter::once(s.len()..s.len())) {
        if block.start < end {
            continue;
        }
        paragraphs.extend(written(&s[end..block.start], &mut scan));
        if !block.is_empty() {
            let _ = blocks_in(&s[block.clone()], &mut scan);
            let typed = s[block.start..block.end].trim_end_matches(['\r', '\n']);
            paragraphs.push(footnote_source::markdown_beside_pictures(typed));
        }
        end = block.end;
    }
    paragraphs.join("\n\n")
}

/// The manuscript as one Markdown file — the text `grimoire compile` writes.
pub(crate) fn markdown(b: &Book) -> String {
    let mut labels = footnote_source::Labels::default();
    let mut out = String::new();
    let count = commas(rounded_words(b.total));
    if b.front.is_empty() {
        if !b.author.is_empty() {
            let _ = writeln!(out, "{}  ", b.author);
        }
        let _ = writeln!(out, "\nabout {count} words\n");
        let _ = writeln!(out, "# {}\n", b.title);
        if !b.author.is_empty() {
            let _ = writeln!(out, "by {}\n", b.author);
        }
    } else {
        // Front matter owns the title page.
        for f in &b.front {
            let _ = writeln!(
                out,
                "{}\n",
                labels.scene(footnote_source::markdown_beside_pictures(f))
            );
        }
        let _ = writeln!(out, "\nabout {count} words\n");
    }

    let mut last: Option<&Piece> = None;
    for piece in &b.pieces {
        match piece {
            Piece::Part { title, .. } => {
                let _ = writeln!(out, "\n# {}\n", title.to_uppercase());
            }
            Piece::Chapter {
                number,
                title,
                scenes,
                ..
            } => {
                let (heading, name) = chapter_heading(*number, title, b.look.chapter_heading);
                let _ = writeln!(out, "\n## {heading}\n");
                if let Some(name) = name {
                    let _ = writeln!(out, "*{name}*\n");
                }
                for (i, s) in scenes.iter().enumerate() {
                    // Shunn: a scene break is `#` alone on a line. Escaped so
                    // Markdown renders a literal hash, not an empty heading.
                    if i > 0 {
                        let _ = writeln!(out, "\n\\#\n");
                    }
                    let _ = writeln!(out, "{}", labels.scene(md_paragraphs(s, &b.pictures)));
                }
            }
            Piece::Scene(s) => {
                // Two loose scenes side by side are two scenes, and get the
                // break a chapter's scenes do.
                if matches!(last, Some(Piece::Scene(_))) {
                    let _ = writeln!(out, "\n\\#\n");
                }
                let _ = writeln!(out, "{}", labels.scene(md_paragraphs(s, &b.pictures)));
            }
        }
        last = Some(piece);
    }
    if let Some(end) = b.look.ending.text().filter(|_| b.to_the_end) {
        let _ = writeln!(out, "\n{end}");
    }
    out
}

// ── zip ──────────────────────────────────────────────────────────────

/// Pack text files into a zip, in order. `mimetype` is stored uncompressed,
/// which EPUB requires so a reader can recognise the file by its first bytes.
pub(crate) fn pack<T: AsRef<[u8]>>(entries: &[(String, T)]) -> Result<Vec<u8>> {
    use chrono::{Datelike, Timelike};
    use zip::CompressionMethod;
    use zip::write::SimpleFileOptions;

    let now = chrono::Local::now();
    let stamp = zip::DateTime::from_date_and_time(
        now.year().clamp(1980, 2107) as u16,
        now.month() as u8,
        now.day() as u8,
        now.hour() as u8,
        now.minute() as u8,
        now.second() as u8,
    )
    .unwrap_or_default();

    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in entries {
        let method = if name == "mimetype" {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let opts = SimpleFileOptions::default()
            .compression_method(method)
            .last_modified_time(stamp);
        z.start_file(name.as_str(), opts)?;
        z.write_all(text.as_ref())?;
    }
    Ok(z.finish()?.into_inner())
}

// ── DOCX ─────────────────────────────────────────────────────────────

const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const W_NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// The page and type the manuscript settings add up to. All lengths in
/// twentieths of a point (twips): 1440 to the inch.
struct Look {
    font: &'static str,
    /// Classic: italics become underlines, typography back to typewriter.
    classic: bool,
    hyphen: typeset::SpacedHyphen,
    width: u32,
    height: u32,
    margin: u32,
    /// `w:line` for the body: 480 double, 360 one-and-a-half.
    line: u32,
    /// Blank lines above a chapter heading to put it a third of the way down.
    third: usize,
    /// Blank lines more, under a part heading, to bring the first chapter's
    /// heading to halfway.
    half_more: usize,
    flush_first: bool,
    ending: Option<&'static str>,
    heading: ChapterHeading,
}

impl Look {
    fn of(m: &Manuscript) -> Look {
        let (width, height) = match m.paper {
            Paper::Letter => (12240, 15840),
            Paper::A4 => (11906, 16838),
        };
        let line = match m.spacing {
            Spacing::Double => 480,
            Spacing::OneAndHalf => 360,
        };
        // One body line in points: 12pt type, set at `line`/240 of its
        // leading (~1.15 × the size for these fonts).
        let line_pt = 12.0 * 1.15 * line as f32 / 240.0;
        let page = height as f32 / 20.0;
        // A third of the way down the page, and halfway, measured from the
        // top margin.
        let third_pt = page / 3.0 - 72.0;
        let half_pt = page / 2.0 - 72.0;
        let third = (third_pt / line_pt).round().max(1.0) as usize;
        let half = ((half_pt / line_pt).round() as usize).max(third + 2);
        Look {
            font: match m.format {
                Format::Modern => "Times New Roman",
                Format::Classic => "Courier New",
            },
            classic: m.format == Format::Classic,
            hyphen: m.spaced_hyphen,
            width,
            height,
            margin: 1440,
            line,
            third,
            half_more: half - third - 1,
            flush_first: m.first_paragraph == FirstParagraph::Flush,
            ending: m.ending.text(),
            heading: m.chapter_heading,
        }
    }

    /// Width of the text between the margins: where a right tab sits.
    fn text_width(&self) -> u32 {
        self.width - 2 * self.margin
    }

    fn page(&self) -> String {
        format!(
            "<w:pgSz w:w=\"{}\" w:h=\"{}\"/>\
             <w:pgMar w:top=\"{m}\" w:right=\"{m}\" w:bottom=\"{m}\" w:left=\"{m}\" \
             w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/>",
            self.width,
            self.height,
            m = self.margin
        )
    }

    /// From line to line: Word counts in 240ths of the font's own height.
    fn leading(&self) -> u32 {
        self.line * 276 / 240
    }

    /// Text as this manuscript sets it: typewriter marks for the classic.
    fn text<'t>(&self, s: &'t str) -> Cow<'t, str> {
        if self.classic {
            typeset::plain(s)
        } else {
            Cow::Borrowed(s)
        }
    }
}

struct Para {
    style: &'static str,
    page_break: bool,
    /// A blank line after it, as under a chapter heading.
    gap_after: bool,
    /// Space before it, in twips, overriding the style.
    before: Option<u32>,
    runs: String,
}

impl Para {
    fn new(style: &'static str, runs: String) -> Self {
        Self {
            style,
            page_break: false,
            gap_after: false,
            before: None,
            runs,
        }
    }

    /// `sect` closes a section on this paragraph. Children of `w:pPr` go in
    /// schema order; Word is strict about it.
    fn xml(&self, sect: Option<&str>, line: u32) -> String {
        let mut s = format!("<w:p><w:pPr><w:pStyle w:val=\"{}\"/>", self.style);
        if self.page_break {
            s.push_str("<w:pageBreakBefore/>");
        }
        match (self.before, self.gap_after) {
            (Some(b), true) => {
                let _ = write!(s, "<w:spacing w:before=\"{b}\" w:after=\"{line}\"/>");
            }
            (Some(b), false) => {
                let _ = write!(s, "<w:spacing w:before=\"{b}\"/>");
            }
            (None, true) => {
                let _ = write!(s, "<w:spacing w:after=\"{line}\"/>");
            }
            (None, false) => {}
        }
        if let Some(sect) = sect {
            s.push_str(sect);
        }
        s.push_str("</w:pPr>");
        s.push_str(&self.runs);
        s.push_str("</w:p>\n");
        s
    }
}

fn docx_text(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    format!("<w:r>{}</w:r>", docx_words(text))
}

/// Words inside a run. Word wants its tabs and new lines as signs of its own.
pub(crate) fn docx_words(text: &str) -> String {
    let mut out = String::new();
    for piece in text.split_inclusive(['\n', '\t']) {
        let words = piece.trim_end_matches(['\n', '\t']);
        if !words.is_empty() || piece.is_empty() {
            let _ = write!(
                out,
                "<w:t xml:space=\"preserve\">{}</w:t>",
                xml_escape(words)
            );
        }
        if piece.ends_with('\n') {
            out.push_str("<w:br/>");
        } else if piece.ends_with('\t') {
            out.push_str("<w:tab/>");
        }
    }
    out
}

/// The dot or number before an item. The words after it line up.
fn docx_item(mark: &str, look: &Look) -> String {
    docx_text(&format!("{}\t", look.text(mark)))
}

/// The style of a paragraph that is set to a side.
fn docx_side(side: Side) -> &'static str {
    match side {
        Side::Left => "Unindented",
        Side::Centre => "Centered",
        Side::Right => "RightAligned",
    }
}

fn docx_runs(text: &str, look: &Look) -> String {
    let text = look.text(text);
    let mut out = String::new();
    for r in inline(&text) {
        out.push_str("<w:r>");
        if r.bold || r.italic {
            out.push_str("<w:rPr>");
            if r.bold {
                out.push_str("<w:b/>");
            }
            if r.italic {
                // Shunn Classic: underline what would be italic.
                out.push_str(if look.classic {
                    "<w:u w:val=\"single\"/>"
                } else {
                    "<w:i/>"
                });
            }
            out.push_str("</w:rPr>");
        }
        out.push_str(&docx_words(&r.text));
        out.push_str("</w:r>");
    }
    out
}

/// A body's blocks. `first` is whether the next paragraph opens a chapter or
/// follows a break, for the flush-first-paragraph setting.
fn docx_blocks(
    body: &str,
    front: bool,
    look: &Look,
    first: &mut bool,
    out: &mut Vec<Para>,
    footnotes: &mut docx_footnotes::Footnotes,
) -> Result<()> {
    if let Some(paragraphs) = footnotes.scene(body, front, look, first)? {
        out.extend(paragraphs);
        return Ok(());
    }
    for block in blocks(body) {
        let para = match block {
            Block::Para(t) => {
                let style = if front || (*first && look.flush_first) {
                    "Unindented"
                } else {
                    "Normal"
                };
                *first = false;
                Para::new(style, docx_runs(t, look))
            }
            Block::Heading(t) => {
                *first = true;
                Para::new("Centered", docx_runs(t, look))
            }
            Block::Break => {
                *first = true;
                Para::new("SceneBreak", docx_text("#"))
            }
            Block::Quote(lines) => {
                *first = true;
                out.extend(lines.iter().map(|t| Para::new("Quote", docx_runs(t, look))));
                continue;
            }
            Block::Item(mark, t) => {
                *first = true;
                Para::new("ListItem", docx_item(mark, look) + &docx_runs(t, look))
            }
            Block::Set(side, t) => {
                *first = true;
                Para::new(docx_side(side), docx_runs(t, look))
            }
            Block::Picture(found, typed) => {
                match drawn::word_paras(&mut footnotes.drawings, &footnotes.pictures, found, look) {
                    Some(paras) => out.extend(paras),
                    None => out.push(Para::new("Centered", docx_text(typed))),
                }
                *first = true;
                continue;
            }
        };
        out.push(para);
    }
    Ok(())
}

/// Title case as typed for the modern format; capitals for the classic
/// typewriter page.
fn title_line(b: &Book, look: &Look) -> String {
    if look.classic {
        b.title.to_uppercase()
    } else {
        b.title.to_string()
    }
}

/// The Word file, how many footnotes it has, and the same pages as Typst.
fn docx(b: &Book) -> Result<(Vec<u8>, usize, String)> {
    let look = Look::of(b.look);
    let mut footnotes = docx_footnotes::Footnotes::with(&b.pictures);
    // Section one: the title page, or the author's own front matter. No
    // running header here.
    let count = format!("about {} words", commas(rounded_words(b.total)));
    let tab = "<w:r><w:tab/></w:r>";
    let mut opening: Vec<Para> = Vec::new();
    if b.front.is_empty() {
        // Shunn's novel title page: the contact block top left, single-
        // spaced, the word count top right; title and byline centred halfway
        // down.
        let c = b.contact;
        let legal = if c.legal_name.trim().is_empty() {
            b.author
        } else {
            c.legal_name.trim()
        };
        let mut block: Vec<String> = vec![legal.to_string()];
        block.extend(c.address.iter().map(|l| l.trim().to_string()));
        block.push(c.phone.trim().to_string());
        block.push(c.email.trim().to_string());
        block.retain(|l| !l.is_empty());
        let agent: Vec<&str> = c
            .agent
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        let first = block.first().cloned().unwrap_or_default();
        opening.push(Para::new(
            "TitlePageLine",
            format!("{}{tab}{}", docx_text(&first), docx_text(&count)),
        ));
        for l in block.iter().skip(1) {
            opening.push(Para::new("TitlePageLine", docx_text(l)));
        }
        if !agent.is_empty() {
            opening.push(Para::new("TitlePageLine", String::new()));
            for l in &agent {
                opening.push(Para::new("TitlePageLine", docx_text(l)));
            }
        }
        // Halfway down the page, whatever the block above took.
        let lines_above = opening.len() as u32;
        let single = 276; // one 12pt line, single-spaced
        let half = look.height / 2 - look.margin;
        let mut t = Para::new("Title", docx_runs(&title_line(b, &look), &look));
        t.before = Some(half.saturating_sub(lines_above * single).max(single));
        opening.push(t);
        if !b.author.is_empty() {
            opening.push(Para::new(
                "Centered",
                docx_text(&format!("by {}", b.author)),
            ));
        }
    } else {
        opening.push(Para::new(
            "TitlePageLine",
            format!("{tab}{}", docx_text(&count)),
        ));
        for (i, f) in b.front.iter().enumerate() {
            let start = opening.len();
            let mut first = false;
            docx_blocks(f, true, &look, &mut first, &mut opening, &mut footnotes)?;
            if i > 0 && start < opening.len() {
                opening[start].page_break = true;
            }
        }
    }

    // Section two: the book, numbered from 1, header on every page.
    let mut body: Vec<Para> = Vec::new();
    let blanks = |n: usize, body: &mut Vec<Para>| {
        for _ in 0..n {
            body.push(Para::new("Blank", String::new()));
        }
    };
    // A part heading shares its first chapter's page (Shunn): the part a
    // third of the way down, the chapter heading halfway.
    let mut under_part = false;
    let mut last: Option<&Piece> = None;
    for piece in &b.pieces {
        let prev = last.replace(piece);
        let start = body.len();
        match piece {
            Piece::Part { title, .. } => {
                blanks(look.third, &mut body);
                body.push(Para::new("Heading1", docx_runs(title, &look)));
                under_part = true;
            }
            Piece::Chapter {
                number,
                title,
                scenes,
                ..
            } => {
                let new_page = !under_part;
                if under_part {
                    blanks(look.half_more, &mut body);
                } else {
                    blanks(look.third, &mut body);
                }
                under_part = false;
                let (heading, name) = chapter_heading(*number, title, look.heading);
                body.push(Para::new("Heading2", docx_runs(&heading, &look)));
                if let Some(name) = name {
                    body.push(Para::new("ChapterTitle", docx_runs(&name, &look)));
                }
                if let Some(last) = body.last_mut() {
                    last.gap_after = true;
                }
                let mut first = true;
                for (i, s) in scenes.iter().enumerate() {
                    if i > 0 {
                        body.push(Para::new("SceneBreak", docx_text("#")));
                        first = true;
                    }
                    docx_blocks(s, false, &look, &mut first, &mut body, &mut footnotes)?;
                }
                if start > 0 && new_page {
                    body[start].page_break = true;
                }
                continue;
            }
            Piece::Scene(s) => {
                under_part = false;
                let mut first = false;
                // Two loose scenes side by side are two scenes, and get the
                // break a chapter's scenes do.
                if matches!(prev, Some(Piece::Scene(_))) {
                    body.push(Para::new("SceneBreak", docx_text("#")));
                    first = true;
                }
                docx_blocks(s, false, &look, &mut first, &mut body, &mut footnotes)?;
            }
        }
        // A part opens a new page; the first thing in the section already is.
        if start > 0 && start < body.len() && matches!(piece, Piece::Part { .. }) {
            body[start].page_break = true;
        }
    }
    if let Some(end) = look.ending.filter(|_| b.to_the_end) {
        body.push(Para::new("Centered", docx_text(end)));
    }

    let mut doc = format!("{XML_HEAD}<w:document xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"><w:body>\n");
    let title_sect = format!("<w:sectPr>{}</w:sectPr>", look.page());
    let last = opening.len() - 1;
    for (i, para) in opening.iter().enumerate() {
        doc.push_str(&para.xml((i == last).then_some(title_sect.as_str()), look.line));
    }
    for para in &body {
        doc.push_str(&para.xml(None, look.line));
    }
    let _ = write!(
        doc,
        "<w:sectPr><w:headerReference w:type=\"default\" r:id=\"rIdHeader\"/>{}\
         <w:pgNumType w:start=\"1\"/></w:sectPr>\n</w:body></w:document>\n",
        look.page()
    );

    let header = page_header(&header_text(b));
    let typst = pages::document(b, &look, &opening, &body, &footnotes)?;
    let (bytes, notes) = docx_package(&b.title, b.author, doc, header, &look, footnotes, false)?;
    Ok((bytes, notes, typst))
}

fn page_header(text: &str) -> String {
    format!(
        "{XML_HEAD}<w:hdr xmlns:w=\"{W_NS}\" xmlns:r=\"{R_NS}\"><w:p><w:pPr><w:pStyle w:val=\"Header\"/></w:pPr>\
         {}<w:r><w:fldChar w:fldCharType=\"begin\"/></w:r>\
         <w:r><w:instrText xml:space=\"preserve\"> PAGE </w:instrText></w:r>\
         <w:r><w:fldChar w:fldCharType=\"separate\"/></w:r><w:r><w:t>1</w:t></w:r>\
         <w:r><w:fldChar w:fldCharType=\"end\"/></w:r></w:p></w:hdr>\n",
        docx_text(text)
    )
}

fn docx_package(
    title: &str,
    author: &str,
    doc: String,
    header: String,
    look: &Look,
    footnotes: docx_footnotes::Footnotes,
    mla: bool,
) -> Result<(Vec<u8>, usize)> {
    let now = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let core = format!(
        "{XML_HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
         <dc:title>{}</dc:title><dc:creator>{}</dc:creator>\
         <dcterms:created xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:created>\
         <dcterms:modified xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:modified>\
         </cp:coreProperties>\n",
        xml_escape(title),
        xml_escape(author)
    );

    let files = [
        ("[Content_Types].xml", DOCX_CONTENT_TYPES.to_string()),
        ("_rels/.rels", DOCX_RELS.to_string()),
        ("docProps/core.xml", core),
        ("docProps/app.xml", DOCX_APP.to_string()),
        ("word/document.xml", doc),
        (
            "word/_rels/document.xml.rels",
            DOCX_DOCUMENT_RELS.to_string(),
        ),
        (
            "word/styles.xml",
            if mla {
                let style = r#"<w:style w:type="paragraph" w:styleId="MlaWorksCited"><w:name w:val="Works Cited"/><w:basedOn w:val="Normal"/><w:pPr><w:ind w:left="720" w:hanging="720"/></w:pPr></w:style>"#;
                docx_styles(look).replace("</w:styles>", &format!("{style}</w:styles>"))
            } else {
                docx_styles(look)
            },
        ),
        ("word/settings.xml", DOCX_SETTINGS.to_string()),
        ("word/header1.xml", header),
    ];
    let mut entries: Vec<(String, String)> =
        files.into_iter().map(|(n, t)| (n.to_string(), t)).collect();
    if !footnotes.is_empty() {
        for (name, xml) in &mut entries {
            match name.as_str() {
                "[Content_Types].xml" => *xml=xml.replace("</Types>","<Override PartName=\"/word/footnotes.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml\"/></Types>"),
                "word/_rels/document.xml.rels" => *xml=xml.replace("</Relationships>","<Relationship Id=\"rIdFootnotes\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes\" Target=\"footnotes.xml\"/></Relationships>"),
                "word/settings.xml" => *xml=xml.replace("<w:compat>","<w:footnotePr><w:pos w:val=\"pageBottom\"/><w:footnote w:id=\"-1\"/><w:footnote w:id=\"0\"/></w:footnotePr><w:compat>"),
                "word/styles.xml" => *xml=xml.replace("</w:styles>",&format!("<w:style w:type=\"paragraph\" w:styleId=\"FootnoteText\"><w:name w:val=\"Footnote Text\"/><w:basedOn w:val=\"Normal\"/><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"{}\" w:lineRule=\"auto\"/><w:ind w:left=\"0\" w:right=\"0\" w:firstLine=\"0\"/></w:pPr><w:rPr><w:rFonts w:ascii=\"{}\" w:hAnsi=\"{}\"/><w:sz w:val=\"{}\"/><w:szCs w:val=\"{}\"/></w:rPr></w:style><w:style w:type=\"character\" w:styleId=\"FootnoteReference\"><w:name w:val=\"Footnote Reference\"/><w:rPr><w:vertAlign w:val=\"superscript\"/></w:rPr></w:style></w:styles>",if mla {480} else {240},look.font,look.font,if mla {24} else {20},if mla {24} else {20})),
                _=>{}
            }
        }
        entries.push(("word/footnotes.xml".into(), footnotes.xml()));
    }
    let parts = footnotes.pictures.word_parts(entries);
    Ok((pack(&parts)?, footnotes.len()))
}

const DOCX_CONTENT_TYPES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/>\
<Override PartName=\"/word/settings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml\"/>\
<Override PartName=\"/word/header1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml\"/>\
<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
<Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\
</Types>
";

const DOCX_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"word/document.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
<Relationship Id=\"rId3\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/extended-properties\" Target=\"docProps/app.xml\"/>\
</Relationships>
";

const DOCX_DOCUMENT_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rIdStyles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>\
<Relationship Id=\"rIdSettings\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings\" Target=\"settings.xml\"/>\
<Relationship Id=\"rIdHeader\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/header\" Target=\"header1.xml\"/>\
</Relationships>
";

const DOCX_APP: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\"><Application>Grimoire</Application></Properties>
";

/// Compatibility mode 15 keeps Word from opening the file in compatibility view.
const DOCX_SETTINGS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>
<w:settings xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
<w:defaultTabStop w:val=\"720\"/>\
<w:compat><w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat>\
</w:settings>
";

/// Every style names its font, size and weight outright. Word would inherit
/// them, but LibreOffice lays its own defaults under headings and titles.
fn docx_styles(look: &Look) -> String {
    let face = look.font;
    let font = format!(
        "<w:rFonts w:ascii=\"{face}\" w:hAnsi=\"{face}\" w:eastAsia=\"{face}\" w:cs=\"{face}\"/>"
    );
    let plain = format!(
        "<w:rPr>{font}<w:b w:val=\"0\"/><w:bCs w:val=\"0\"/><w:i w:val=\"0\"/><w:iCs w:val=\"0\"/>\
         <w:color w:val=\"000000\"/><w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/></w:rPr>"
    );
    let right = look.text_width();
    let single = "<w:spacing w:line=\"240\" w:lineRule=\"auto\"/>";
    let title_page = format!(
        "<w:tabs><w:tab w:val=\"right\" w:pos=\"{right}\"/></w:tabs>{single}<w:ind w:firstLine=\"0\"/>"
    );
    let header = format!(
        "<w:tabs><w:tab w:val=\"right\" w:pos=\"{right}\"/></w:tabs>{single}<w:ind w:firstLine=\"0\"/><w:jc w:val=\"right\"/>"
    );
    // (id, name, pPr contents)
    let styles: [(&str, &str, String); 15] = [
        (
            "Heading1",
            "heading 1",
            "<w:keepNext/><w:keepLines/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/><w:outlineLvl w:val=\"0\"/>".into(),
        ),
        (
            "Heading2",
            "heading 2",
            "<w:keepNext/><w:keepLines/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/><w:outlineLvl w:val=\"1\"/>".into(),
        ),
        // The empty lines that bring a chapter heading down the page.
        (
            "Blank",
            "Blank Line",
            "<w:keepNext/><w:ind w:firstLine=\"0\"/>".into(),
        ),
        // The title sits about halfway down its page (space set per title page).
        (
            "Title",
            "Title",
            "<w:keepNext/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/>".into(),
        ),
        (
            "ChapterTitle",
            "Chapter Title",
            "<w:keepNext/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/>".into(),
        ),
        (
            "SceneBreak",
            "Scene Break",
            "<w:keepNext/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/>".into(),
        ),
        (
            "Centered",
            "Centered",
            "<w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/>".into(),
        ),
        (
            "Unindented",
            "Unindented",
            "<w:ind w:firstLine=\"0\"/>".into(),
        ),
        (
            "Quote",
            "Quote",
            "<w:ind w:left=\"720\" w:right=\"720\" w:firstLine=\"0\"/>".into(),
        ),
        (
            "RightAligned",
            "Right Aligned",
            "<w:ind w:firstLine=\"0\"/><w:jc w:val=\"right\"/>".into(),
        ),
        // A line as high as the picture in it, whatever the others are.
        (
            "Picture",
            "Picture",
            "<w:keepNext/><w:spacing w:before=\"240\" w:after=\"120\" w:line=\"240\" w:lineRule=\"auto\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/>".into(),
        ),
        (
            "Caption",
            "caption",
            "<w:spacing w:after=\"240\" w:line=\"240\" w:lineRule=\"auto\"/><w:ind w:firstLine=\"0\"/><w:jc w:val=\"center\"/>".into(),
        ),
        // The dot or number stands left of the words.
        (
            "ListItem",
            "List Item",
            "<w:ind w:left=\"1080\" w:hanging=\"360\"/>".into(),
        ),
        // Contact block top left, word count top right, single-spaced.
        ("TitlePageLine", "Title Page Line", title_page),
        ("Header", "header", header),
    ];

    let line = look.line;
    let mut s = format!(
        "{XML_HEAD}<w:styles xmlns:w=\"{W_NS}\">\
         <w:docDefaults><w:rPrDefault><w:rPr>{font}<w:sz w:val=\"24\"/><w:szCs w:val=\"24\"/>\
         <w:lang w:val=\"en-US\" w:eastAsia=\"en-US\" w:bidi=\"ar-SA\"/></w:rPr></w:rPrDefault>\
         <w:pPrDefault><w:pPr><w:spacing w:after=\"0\" w:line=\"{line}\" w:lineRule=\"auto\"/></w:pPr></w:pPrDefault>\
         </w:docDefaults>\n\
         <w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/>\
         <w:pPr><w:widowControl/><w:ind w:firstLine=\"720\"/></w:pPr>{plain}</w:style>\n\
         <w:style w:type=\"character\" w:default=\"1\" w:styleId=\"DefaultParagraphFont\">\
         <w:name w:val=\"Default Paragraph Font\"/><w:uiPriority w:val=\"1\"/><w:semiHidden/></w:style>\n"
    );
    for (id, name, ppr) in styles {
        let _ = writeln!(
            s,
            "<w:style w:type=\"paragraph\" w:styleId=\"{id}\"><w:name w:val=\"{name}\"/>\
             <w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:pPr>{ppr}</w:pPr>{plain}</w:style>"
        );
    }
    s.push_str("</w:styles>\n");
    s
}

// ── EPUB ─────────────────────────────────────────────────────────────

struct Toc {
    label: String,
    href: String,
    kids: Vec<Toc>,
}

/// File a contents entry `level` deep, under the latest entry at each level
/// above it.
fn toc_insert(list: &mut Vec<Toc>, level: usize, entry: Toc) {
    match list.last_mut() {
        Some(last) if level > 0 => toc_insert(&mut last.kids, level - 1, entry),
        _ => list.push(entry),
    }
}

fn toc_depth(list: &[Toc]) -> usize {
    list.iter()
        .map(|t| 1 + toc_depth(&t.kids))
        .max()
        .unwrap_or(0)
}

fn nav_list(list: &[Toc], out: &mut String) {
    out.push_str("<ol>\n");
    for t in list {
        let _ = write!(
            out,
            "<li><a href=\"{}\">{}</a>",
            xml_escape(&t.href),
            xml_escape(&t.label)
        );
        if !t.kids.is_empty() {
            out.push('\n');
            nav_list(&t.kids, out);
        }
        out.push_str("</li>\n");
    }
    out.push_str("</ol>\n");
}

fn ncx_points(list: &[Toc], order: &mut usize, out: &mut String) {
    for t in list {
        *order += 1;
        let _ = writeln!(
            out,
            "<navPoint id=\"nav-{o}\" playOrder=\"{o}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/>",
            xml_escape(&t.label),
            xml_escape(&t.href),
            o = *order
        );
        ncx_points(&t.kids, order, out);
        out.push_str("</navPoint>\n");
    }
}

fn html_inline(text: &str) -> String {
    let mut out = String::new();
    for r in inline(text) {
        let t = xml_escape(&r.text).replace('\n', "<br/>\n");
        match (r.bold, r.italic) {
            (true, true) => {
                let _ = write!(out, "<strong><em>{t}</em></strong>");
            }
            (true, false) => {
                let _ = write!(out, "<strong>{t}</strong>");
            }
            (false, true) => {
                let _ = write!(out, "<em>{t}</em>");
            }
            (false, false) => out.push_str(&t),
        }
    }
    out
}

/// Paragraphs in book style: the first after a heading or break isn't indented.
fn html_blocks(body: &str, pictures: &Pictures) -> String {
    let mut out = String::new();
    let mut first = true;
    for block in blocks(body) {
        match block {
            Block::Para(t) => {
                let class = if first { " class=\"first\"" } else { "" };
                let _ = writeln!(out, "<p{class}>{}</p>", html_inline(t));
                first = false;
            }
            Block::Heading(t) => {
                let _ = writeln!(out, "<h3>{}</h3>", html_inline(t));
                first = true;
            }
            Block::Break => {
                out.push_str("<p class=\"break\">* * *</p>\n");
                first = true;
            }
            Block::Quote(lines) => {
                out.push_str("<blockquote>\n");
                let mut gap = false;
                for t in lines {
                    if t.is_empty() {
                        gap = true;
                        continue;
                    }
                    let class = if gap { " class=\"gap\"" } else { "" };
                    let _ = writeln!(out, "<p{class}>{}</p>", html_inline(t));
                    gap = false;
                }
                out.push_str("</blockquote>\n");
                first = true;
            }
            Block::Item(mark, t) => {
                let _ = writeln!(out, "<p class=\"item\">{mark} {}</p>", html_inline(t));
                first = true;
            }
            Block::Set(side, t) => {
                let words = if t.is_empty() {
                    "\u{a0}".to_string()
                } else {
                    html_inline(t)
                };
                let _ = writeln!(out, "<p class=\"{}\">{words}</p>", html_side(side));
                first = true;
            }
            Block::Picture(found, typed) => {
                let said = pictures.html(found).unwrap_or_else(|| xml_escape(typed));
                let _ = writeln!(out, "<p class=\"center\">{said}</p>");
                first = true;
            }
        }
    }
    out
}

fn html_side(side: Side) -> &'static str {
    match side {
        Side::Left => "first",
        Side::Centre => "center",
        Side::Right => "right",
    }
}

fn xhtml_lang(title: &str, body: &str, lang: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n\
         <html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\" xml:lang=\"{lang}\" lang=\"{lang}\">\n\
         <head>\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"style.css\"/>\n</head>\n\
         <body>\n{body}\n</body>\n</html>\n",
        xml_escape(title)
    )
}

/// The same book always gets the same identifier, so a reader's library
/// updates it rather than shelving a second copy. FNV-1a, spelled out here
/// because std's hasher may change between Rust releases.
fn book_id(title: &str, author: &str) -> String {
    let fnv = |seed: u64| {
        let mut h = 0xcbf2_9ce4_8422_2325u64 ^ seed;
        for &byte in title
            .as_bytes()
            .iter()
            .chain(b"\x00")
            .chain(author.as_bytes())
        {
            h ^= u64::from(byte);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    };
    let (a, b) = (fnv(0), fnv(0x9e37_79b9_7f4a_7c15));
    // Laid out as a UUID: version 8 (custom), RFC 4122 variant.
    let a = (a & !0xf000) | 0x8000;
    let b = (b & !(0xc0u64 << 56)) | (0x80u64 << 56);
    format!(
        "urn:uuid:{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xffff,
        b >> 48,
        b & 0xffff_ffff_ffff
    )
}

const EPUB_CSS: &str = "body { margin: 0 5%; }
h1, h2, h3 { font-weight: normal; text-align: center; }
p { margin: 0; text-indent: 1.5em; line-height: 1.4; }
p.first { text-indent: 0; }
p.break { margin: 1.2em 0; text-align: center; text-indent: 0; letter-spacing: 0.3em; }
blockquote { margin: 1em 2em; }
blockquote p { text-indent: 0; }
blockquote p.gap { margin-top: 1.4em; }
p.center { text-align: center; text-indent: 0; }
p.right { text-align: right; text-indent: 0; }
p.item { margin-left: 3em; text-indent: -1.5em; }
img.picture { display: block; margin: 1em auto 0.5em; max-width: 100%; max-height: 90vh; }
span.caption { display: block; margin-bottom: 1em; text-align: center; text-indent: 0; font-size: 0.9em; }
.cover { margin: 0; padding: 0; text-align: center; }
.cover img { max-width: 100%; max-height: 100%; height: 100%; }
.titlepage { text-align: center; }
.titlepage h1 { margin: 6em 0 1em; font-size: 2em; }
.titlepage p.byline { font-size: 1.2em; text-indent: 0; }
.front p, .back p { text-indent: 0; margin-bottom: 0.6em; }
.front p.item, .back p.item { text-indent: -1.5em; }
.front blockquote p, .back blockquote p { margin-bottom: 0; }
.front h3, .back h3 { font-size: 1.5em; margin: 2em 0 1em; }
.contents h1 { margin: 2em 0 1em; font-size: 1.5em; }
.contents ol { list-style: none; padding: 0; margin: 0 auto; }
.contents li { margin: 0.4em 0; text-align: left; }
.contents li li { margin-left: 1.5em; }
.contents a { text-decoration: none; color: inherit; }
.part h1 { margin-top: 8em; font-size: 1.8em; letter-spacing: 0.08em; }
.chapter h2 { margin: 4em 0 2em; font-size: 1.1em; }
.chapter h2 .number { font-variant: small-caps; letter-spacing: 0.12em; }
.chapter h2 .name { font-size: 1.5em; font-style: italic; letter-spacing: 0; line-height: 2; }
h3 { font-size: 1em; margin: 1em 0; }
";

/// What an EPUB carries beyond the manuscript: `[ebook]` metadata, back
/// matter, a cover.
pub(crate) struct Extras<'a> {
    pub meta: &'a crate::project::EbookMeta,
    pub back: Vec<Cow<'a, str>>,
    /// Media subtype (`jpeg` / `png`) and the image.
    pub cover: Option<(&'static str, Vec<u8>)>,
}

/// The first heading of a page, for its contents entry ("About the Author").
fn page_label(body: &str) -> Option<String> {
    blocks(body).into_iter().find_map(|b| match b {
        Block::Heading(h) => Some(plain(h).replace('\n', " ")),
        _ => None,
    })
}

/// An ISBN's digits (and a final X), without the hyphens.
fn isbn_digits(isbn: &str) -> String {
    isbn.chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, 'X' | 'x'))
        .collect::<String>()
        .to_uppercase()
}

/// An ISBN as a URN: digits (and a final X) only.
fn isbn_urn(isbn: &str) -> Option<String> {
    let digits = isbn_digits(isbn);
    matches!(digits.len(), 10 | 13).then(|| format!("urn:isbn:{digits}"))
}

/// What's wrong with an ISBN, if something is: too few digits, or a slip
/// that its last digit, which is worked out from the others, gives away.
pub fn isbn_trouble(isbn: &str) -> Option<String> {
    if isbn.trim().is_empty() {
        return None;
    }
    let digits = isbn_digits(isbn);
    let n = digits.len();
    if !matches!(n, 10 | 13) {
        return Some(format!(
            "An ISBN has 13 digits, or 10 in an old one. This has {n}."
        ));
    }
    let worth = |c: char| c.to_digit(10).unwrap_or(10);
    let sum: u32 = digits
        .chars()
        .enumerate()
        .map(|(i, c)| match n {
            10 => (10 - i as u32) * worth(c),
            _ => [1, 3][i % 2] * worth(c),
        })
        .sum();
    // An X is worth ten, and only ever comes last in a short one.
    let x = digits.find('X').is_some_and(|i| n == 13 || i < 9);
    let of = if n == 10 { 11 } else { 10 };
    (x || !sum.is_multiple_of(of))
        .then(|| "Those digits don't add up. One of them is probably a slip.".into())
}

#[cfg(test)]
fn epub(b: &Book) -> Result<Vec<u8>> {
    let meta = crate::project::EbookMeta::default();
    epub_with(
        b,
        &Extras {
            meta: &meta,
            back: Vec::new(),
            cover: None,
        },
    )
}

/// `id`, or `id-2`, `id-3`… if a page already has that name: two files of
/// one name would stop the EPUB being written at all.
fn unique_id<T, U>(docs: &[(String, String, T, U)], id: String) -> String {
    let taken = |id: &str| docs.iter().any(|(_, have, _, _)| have == id);
    if !taken(&id) {
        return id;
    }
    (2..)
        .map(|n| format!("{id}-{n}"))
        .find(|c| !taken(c))
        .unwrap_or(id)
}

fn epub_with(b: &Book, x: &Extras) -> Result<Vec<u8>> {
    let mut footnotes = epub_footnotes::Footnotes::with(&b.pictures);
    let lang = xml_escape(x.meta.language());
    let page = |title: &str, body: &str| xhtml_lang(title, body, &lang);
    // (file, id, xhtml, properties)
    let mut docs: Vec<(String, String, String, &'static str)> = Vec::new();
    let mut toc: Vec<Toc> = Vec::new();

    // The cover first, so a reader opens on it and a store's preview shows it.
    let cover = x.cover.as_ref().map(|(kind, bytes)| {
        let ext = if *kind == "jpeg" { "jpg" } else { "png" };
        (format!("images/cover.{ext}"), *kind, bytes)
    });
    if let Some((href, _, _)) = &cover {
        let body = format!(
            "<section class=\"cover\" epub:type=\"cover\">\n<img src=\"{href}\" alt=\"{}\"/>\n</section>",
            xml_escape(&b.title)
        );
        docs.push((
            "cover.xhtml".into(),
            "cover".into(),
            page(&b.title, &body),
            "",
        ));
    }
    let title_at = docs.len();

    if b.front.is_empty() {
        let mut body = String::from("<div class=\"titlepage\" epub:type=\"titlepage\">\n");
        let _ = writeln!(body, "<h1 class=\"title\">{}</h1>", xml_escape(&b.title));
        if !b.author.is_empty() {
            let _ = writeln!(body, "<p class=\"byline\">{}</p>", xml_escape(b.author));
        }
        body.push_str("</div>");
        docs.push((
            "title.xhtml".into(),
            "title".into(),
            page(&b.title, &body),
            "",
        ));
    } else {
        for (i, f) in b.front.iter().enumerate() {
            let body = format!(
                "<div class=\"front\">\n{}</div>",
                footnotes.scene(f, b.look.spaced_hyphen)?
            );
            docs.push((
                format!("front-{}.xhtml", i + 1),
                format!("front-{}", i + 1),
                page(&b.title, &body),
                "",
            ));
        }
    }
    toc.push(Toc {
        label: "Title Page".into(),
        href: docs[title_at].0.clone(),
        kids: Vec::new(),
    });
    // The contents page goes here, once the chapters are known.
    let contents_at = docs.len();
    let opening = contents_at + 1;

    let (mut part_no, mut text_no, mut chapter_no) = (0, 0, 0);
    for piece in &b.pieces {
        match piece {
            Piece::Part { title, depth } => {
                part_no += 1;
                let id = unique_id(&docs, format!("part-{part_no:02}"));
                let body = format!(
                    "<div class=\"part\" epub:type=\"part\">\n<h1>{}</h1>\n</div>",
                    html_inline(title)
                );
                let file = format!("{id}.xhtml");
                toc_insert(
                    &mut toc,
                    *depth,
                    Toc {
                        label: plain(title),
                        href: file.clone(),
                        kids: Vec::new(),
                    },
                );
                docs.push((file, id, page(&plain(title), &body), ""));
            }
            Piece::Chapter {
                number,
                title,
                depth,
                scenes,
            } => {
                chapter_no += 1;
                let (heading, name) = chapter_heading(*number, title, b.look.chapter_heading);
                let name = name.as_deref();
                // EPUB's own words for the chapters that take no number.
                let first = title.split_whitespace().next().unwrap_or("");
                let kind = match first.trim_end_matches(':').to_lowercase().as_str() {
                    "prologue" if number.is_none() => "prologue",
                    "epilogue" if number.is_none() => "epilogue",
                    "foreword" if number.is_none() => "foreword",
                    "preface" if number.is_none() => "preface",
                    "introduction" if number.is_none() => "introduction",
                    "afterword" if number.is_none() => "afterword",
                    _ => "chapter",
                };
                let mut body = format!("<div class=\"chapter\" epub:type=\"{kind}\">\n");
                let _ = write!(
                    body,
                    "<h2><span class=\"number\">{}</span>",
                    xml_escape(&heading)
                );
                if let Some(name) = name {
                    let _ = write!(
                        body,
                        "<br/><span class=\"name\">{}</span>",
                        html_inline(name)
                    );
                }
                body.push_str("</h2>\n");
                for (i, s) in scenes.iter().enumerate() {
                    if i > 0 {
                        body.push_str("<p class=\"break\">* * *</p>\n");
                    }
                    body.push_str(&footnotes.scene(s, b.look.spaced_hyphen)?);
                }
                body.push_str("</div>");

                let label = match name {
                    Some(name) => format!("{heading}: {}", plain(name)),
                    None => heading,
                };
                // Numbered chapters keep the book's number in their file name,
                // even in an export of one part.
                // An unnumbered chapter is named for its own first word
                // ("interlude-02") and its place among all the chapters, so
                // it can't take a numbered chapter's name.
                let id = match number {
                    Some(n) => format!("chapter-{n:02}"),
                    None => {
                        let word = slug(first.trim_end_matches(':'));
                        let word = if word.starts_with(|c: char| c.is_ascii_alphabetic()) {
                            word
                        } else {
                            "section".into()
                        };
                        format!("{word}-{chapter_no:02}")
                    }
                };
                let id = unique_id(&docs, id);
                let file = format!("{id}.xhtml");
                toc_insert(
                    &mut toc,
                    *depth,
                    Toc {
                        label: label.clone(),
                        href: file.clone(),
                        kids: Vec::new(),
                    },
                );
                docs.push((file, id, page(&label, &body), ""));
            }
            Piece::Scene(s) => {
                text_no += 1;
                let id = unique_id(&docs, format!("text-{text_no:02}"));
                let body = format!(
                    "<div class=\"text\">\n{}</div>",
                    footnotes.scene(s, b.look.spaced_hyphen)?
                );
                let file = format!("{id}.xhtml");
                // A book of loose scenes alone has no headings to list, so
                // its contents point to where the story starts.
                if text_no == 1 && !b.pieces.iter().any(|p| !matches!(p, Piece::Scene(_))) {
                    toc.push(Toc {
                        label: plain(&b.title),
                        href: file.clone(),
                        kids: Vec::new(),
                    });
                }
                docs.push((file, id, page(&b.title, &body), ""));
            }
        }
    }

    // Back matter after the story: acknowledgements, about the author, also by.
    let back_at = docs.len();
    for (i, text) in x.back.iter().enumerate() {
        let id = format!("back-{}", i + 1);
        let file = format!("{id}.xhtml");
        let label = page_label(text).unwrap_or_else(|| "Afterword".into());
        let body = format!(
            "<section class=\"back\" epub:type=\"backmatter\">\n{}</section>",
            footnotes.scene(text, b.look.spaced_hyphen)?
        );
        toc.push(Toc {
            label: label.clone(),
            href: file.clone(),
            kids: Vec::new(),
        });
        docs.push((file, id, page(&label, &body), ""));
    }

    // A contents page a reader can turn to (KDP asks for one), beside the
    // navigation the reading system uses.
    let mut listing = String::from("<div class=\"contents\">\n<h1>Contents</h1>\n");
    nav_list(&toc[1..], &mut listing);
    listing.push_str("</div>");
    docs.insert(
        contents_at,
        (
            "contents.xhtml".into(),
            "contents".into(),
            page("Contents", &listing),
            "",
        ),
    );
    let back_at = back_at + 1;

    let id = book_id(b.name, b.author);
    let title = xml_escape(&b.title);
    let modified = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let m = x.meta;

    let mut opf = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"book-id\" xml:lang=\"{lang}\">\n\
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n"
    );
    let _ = writeln!(opf, "<dc:identifier id=\"book-id\">{id}</dc:identifier>");
    if let Some(isbn) = isbn_urn(&m.isbn) {
        let _ = writeln!(opf, "<dc:identifier id=\"isbn\">{isbn}</dc:identifier>");
    }
    let _ = writeln!(opf, "<dc:title>{title}</dc:title>");
    if !b.author.is_empty() {
        let _ = writeln!(
            opf,
            "<dc:creator id=\"author\">{}</dc:creator>",
            xml_escape(b.author)
        );
        opf.push_str(
            "<meta refines=\"#author\" property=\"role\" scheme=\"marc:relators\">aut</meta>\n",
        );
    }
    let _ = writeln!(opf, "<dc:language>{lang}</dc:language>");
    let field = |opf: &mut String, tag: &str, value: &str| {
        let v = value.trim();
        if !v.is_empty() {
            let _ = writeln!(opf, "<dc:{tag}>{}</dc:{tag}>", xml_escape(v));
        }
    };
    field(&mut opf, "publisher", &m.publisher);
    field(&mut opf, "description", &m.description);
    field(&mut opf, "rights", &m.rights);
    field(&mut opf, "date", &m.published);
    for subject in &m.subjects {
        field(&mut opf, "subject", subject);
    }
    let series = m.series.trim();
    if !series.is_empty() {
        let _ = writeln!(
            opf,
            "<meta property=\"belongs-to-collection\" id=\"series\">{}</meta>",
            xml_escape(series)
        );
        opf.push_str("<meta refines=\"#series\" property=\"collection-type\">series</meta>\n");
        if let Some(n) = m.series_number {
            let _ = writeln!(
                opf,
                "<meta refines=\"#series\" property=\"group-position\">{n}</meta>"
            );
        }
        // Calibre and Kindle read the older form.
        let _ = writeln!(
            opf,
            "<meta name=\"calibre:series\" content=\"{}\"/>",
            xml_escape(series)
        );
        if let Some(n) = m.series_number {
            let _ = writeln!(opf, "<meta name=\"calibre:series_index\" content=\"{n}\"/>");
        }
    }
    if cover.is_some() {
        // EPUB 2 readers find the cover by this.
        opf.push_str("<meta name=\"cover\" content=\"cover-image\"/>\n");
    }
    let _ = writeln!(opf, "<meta property=\"dcterms:modified\">{modified}</meta>");
    opf.push_str("</metadata>\n<manifest>\n");
    opf.push_str("<item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n");
    opf.push_str("<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n");
    opf.push_str("<item id=\"css\" href=\"style.css\" media-type=\"text/css\"/>\n");
    if let Some((href, kind, _)) = &cover {
        let _ = writeln!(
            opf,
            "<item id=\"cover-image\" href=\"{href}\" media-type=\"image/{kind}\" properties=\"cover-image\"/>"
        );
    }
    let shown = b
        .pictures
        .in_pages(docs.iter().map(|(_, _, text, _)| text.as_str()));
    for (n, (href, media, _)) in shown.iter().enumerate() {
        let _ = writeln!(
            opf,
            "<item id=\"picture-{}\" href=\"{href}\" media-type=\"{media}\"/>",
            n + 1
        );
    }
    for (file, id, _, props) in &docs {
        let props = if props.is_empty() {
            String::new()
        } else {
            format!(" properties=\"{props}\"")
        };
        let _ = writeln!(
            opf,
            "<item id=\"{id}\" href=\"{file}\" media-type=\"application/xhtml+xml\"{props}/>"
        );
    }
    opf.push_str("</manifest>\n<spine toc=\"ncx\">\n");
    for (_, id, _, _) in &docs {
        let _ = writeln!(opf, "<itemref idref=\"{id}\"/>");
    }
    opf.push_str("</spine>\n");
    // EPUB 2's guide, for readers that still look for the cover and text there.
    opf.push_str("<guide>\n");
    if cover.is_some() {
        opf.push_str("<reference type=\"cover\" title=\"Cover\" href=\"cover.xhtml\"/>\n");
    }
    opf.push_str("<reference type=\"toc\" title=\"Contents\" href=\"contents.xhtml\"/>\n");
    if let Some((file, _, _, _)) = docs.get(opening) {
        let _ = writeln!(
            opf,
            "<reference type=\"text\" title=\"Start\" href=\"{file}\"/>"
        );
    }
    opf.push_str("</guide>\n</package>\n");

    let mut nav = String::from("<nav epub:type=\"toc\" id=\"toc\">\n<h1>Contents</h1>\n");
    nav_list(&toc, &mut nav);
    nav.push_str("</nav>\n<nav epub:type=\"landmarks\" id=\"landmarks\" hidden=\"hidden\">\n<h2>Landmarks</h2>\n<ol>\n");
    if cover.is_some() {
        nav.push_str("<li><a epub:type=\"cover\" href=\"cover.xhtml\">Cover</a></li>\n");
    }
    let _ = writeln!(
        nav,
        "<li><a epub:type=\"titlepage\" href=\"{}\">Title Page</a></li>",
        docs[title_at].0
    );
    nav.push_str("<li><a epub:type=\"toc\" href=\"contents.xhtml\">Contents</a></li>\n");
    if let Some((file, _, _, _)) = docs.get(opening) {
        let _ = writeln!(
            nav,
            "<li><a epub:type=\"bodymatter\" href=\"{file}\">Start of the book</a></li>"
        );
    }
    if let Some((file, _, _, _)) = docs.get(back_at).filter(|_| !x.back.is_empty()) {
        let _ = writeln!(
            nav,
            "<li><a epub:type=\"backmatter\" href=\"{file}\">Back matter</a></li>"
        );
    }
    nav.push_str("</ol>\n</nav>");

    let mut ncx = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\" xml:lang=\"{lang}\">\n<head>\n\
         <meta name=\"dtb:uid\" content=\"{id}\"/>\n<meta name=\"dtb:depth\" content=\"{}\"/>\n\
         <meta name=\"dtb:totalPageCount\" content=\"0\"/>\n<meta name=\"dtb:maxPageNumber\" content=\"0\"/>\n\
         </head>\n<docTitle><text>{title}</text></docTitle>\n",
        toc_depth(&toc)
    );
    if !b.author.is_empty() {
        let _ = writeln!(
            ncx,
            "<docAuthor><text>{}</text></docAuthor>",
            xml_escape(b.author)
        );
    }
    ncx.push_str("<navMap>\n");
    ncx_points(&toc, &mut 0, &mut ncx);
    ncx.push_str("</navMap>\n</ncx>\n");

    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("mimetype".into(), b"application/epub+zip".to_vec()),
        (
            "META-INF/container.xml".into(),
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\">\n\
             <rootfiles>\n<rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/>\n\
             </rootfiles>\n</container>\n"
                .into(),
        ),
        ("OEBPS/content.opf".into(), opf.into_bytes()),
        ("OEBPS/nav.xhtml".into(), page("Contents", &nav).into_bytes()),
        ("OEBPS/toc.ncx".into(), ncx.into_bytes()),
        ("OEBPS/style.css".into(), footnotes.css().into_bytes()),
    ];
    if let Some((href, _, bytes)) = &cover {
        entries.push((format!("OEBPS/{href}"), bytes.to_vec()));
    }
    for (href, _, bytes) in shown {
        entries.push((format!("OEBPS/{href}"), bytes.to_vec()));
    }
    entries.extend(
        docs.into_iter()
            .map(|(file, _, text, _)| (format!("OEBPS/{file}"), text.into_bytes())),
    );
    pack(&entries)
}

#[cfg(test)]
mod tests {
    mod pictures;

    use super::*;
    use crate::dice::{Dice, many};
    use std::fs;
    use std::io::Read as _;
    use std::path::Path;

    thread_local! {
        pub(super) static COVER_NAMES: std::cell::Cell<Option<fn(usize)>> = const { std::cell::Cell::new(None) };
    }

    #[test]
    fn r5_text_cover_reports_a_failed_name_lookup() {
        let d = tempfile::tempdir().unwrap();
        let image = d.path().join("lake.png");
        let root = d.path().join("project");
        fs::write(&root, "This is a file now.").unwrap();
        fs::write(&image, crate::pictures::samples::png(2, 2)).unwrap();
        COVER_NAMES.set(Some(|n| assert_eq!(n, 1, "retried a failed lookup")));
        let failure = bring_cover(&root, &image).unwrap_err();
        COVER_NAMES.set(None);
        assert_eq!(fs::read_to_string(root).unwrap(), "This is a file now.");
        assert!(failure.downcast_ref::<std::io::Error>().is_some());
    }

    #[test]
    fn r5_text_a_paperback_accepts_language_tags_with_a_script() {
        let d = tempfile::tempdir().unwrap();
        put(
            d.path(),
            "project.toml",
            "title = 'Water and Ink'\n[ebook]\nlanguage = 'zh-Hant-TW'",
        );
        put(
            d.path(),
            "manuscript/01-Shore/01-Lamp.md",
            "Ink on the shore.",
        );
        let p = Project::load(d.path()).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();
        let pr = crate::export_print::Print {
            layout: crate::export_print::Layout::from_meta(&p.meta.paperback),
            meta: &p.meta.ebook,
            back: Vec::new(),
        };
        let face = crate::export_print::Face {
            family: "Libertinus Serif".into(),
            small_caps: true,
        };
        let pages = crate::export_print::typeset(&b, &pr, &face).unwrap();
        let exports = d.path().join("exports");
        fs::create_dir(&exports).unwrap();
        let pdf = exports.join("water.pdf");
        if crate::pdf::has_typst() {
            crate::pdf::print(&pages, &b.pictures, &pdf).unwrap();
            assert!(pdf.is_file());
            assert!(d.path().join(".grimoire/made.txt").is_file());
        }
        assert!(pages.contains("lang: \"zh\", region: \"TW\""), "{pages}");
        let (_, fodt) = crate::export_print::paperback(&b, &pr).unwrap();
        assert!(fodt.contains("fo:language=\"zh\" fo:country=\"TW\""));
    }

    fn put(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn r4_text_cover_copies_a_target_outside_the_project() {
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let image = other.path().join("lake.png");
        let bytes = crate::pictures::samples::png(2, 2);
        fs::write(&image, &bytes).unwrap();
        let link = project.path().join("lake.png");
        std::os::unix::fs::symlink(&image, &link).unwrap();
        let cover = bring_cover(project.path(), &link).unwrap();
        fs::remove_file(&image).unwrap();
        assert_eq!(fs::read(project.path().join(cover)).unwrap(), bytes);
    }

    #[test]
    fn r4_text_cover_keeps_a_file_that_arrives_before_publication() {
        let project = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let image = other.path().join("lake.png");
        let bytes = crate::pictures::samples::png(2, 2);
        fs::write(&image, &bytes).unwrap();
        crate::atomic::drive::STAGING.set(Some(|path| {
            assert_eq!(path.file_name().unwrap(), "cover.png");
            fs::write(path, b"New words here.").unwrap();
        }));
        let cover = bring_cover(project.path(), &image).unwrap();
        assert_eq!(
            fs::read(project.path().join("cover.png")).unwrap(),
            b"New words here."
        );
        assert_eq!(fs::read(project.path().join(cover)).unwrap(), bytes);
    }

    /// Two acts. Act One: Chapter One (two scenes, prose with italics, smart
    /// quotes, an ampersand), Chapter Two (one scene kept, one cut). Act Two:
    /// a chapter with a title of its own.
    fn book_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grimoire-export-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        put(
            &d,
            "novel.toml",
            "title = \"The Archive\"\nauthor = \"Ada Quill\"\npart_label = \"Act\"\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md",
            "---\ntitle: \"Scene One\"\nstatus: draft\n---\n\n\
             The building had *no* windows on the north face.\n\n\
             “Wait — **now**,” she said, & meant <it>.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/02-Scene-Two.md",
            "Gravel under her boots.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/01-Scene-One.md",
            "A lamp at the far end.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/02-Cut.md",
            "---\ncompile: false\n---\n\nCUT MATERIAL that must not ship.\n",
        );
        put(
            &d,
            "manuscript/02-Act-Two/01-The-Long-Road/01-Road.md",
            "The road ran _on_ and on.\n",
        );
        put(&d, "notes/01-Characters/wren.md", "NOTES never ship.\n");
        d
    }

    fn unzip(bytes: &[u8]) -> Vec<(String, zip::CompressionMethod, String)> {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        (0..z.len())
            .map(|i| {
                let mut f = z.by_index(i).unwrap();
                let mut text = String::new();
                f.read_to_string(&mut text).unwrap();
                (f.name().unwrap().to_string(), f.compression(), text)
            })
            .collect()
    }

    fn entry<'a>(files: &'a [(String, zip::CompressionMethod, String)], name: &str) -> &'a str {
        &files
            .iter()
            .find(|(n, _, _)| n == name)
            .unwrap_or_else(|| panic!("{name} is missing"))
            .2
    }

    /// Parse as XML. XHTML files carry `<!DOCTYPE html>`, which roxmltree
    /// refuses unless told.
    fn xml_doc(text: &str) -> Result<roxmltree::Document<'_>, roxmltree::Error> {
        let opts = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        roxmltree::Document::parse_with_options(text, opts)
    }

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    /// Each paragraph of a DOCX body as (style, text).
    fn docx_paragraphs(xml: &str) -> Vec<(String, String)> {
        let doc = xml_doc(xml).expect("document.xml is well-formed");
        doc.descendants()
            .filter(|n| n.has_tag_name((W, "p")))
            .map(|p| {
                let style = p
                    .descendants()
                    .find(|n| n.has_tag_name((W, "pStyle")))
                    .and_then(|n| n.attribute((W, "val")))
                    .unwrap_or("")
                    .to_string();
                let text = p
                    .descendants()
                    .filter_map(|n| match n.tag_name().name() {
                        "t" => n.text(),
                        "tab" if n.parent().is_some_and(|r| r.has_tag_name((W, "r"))) => Some("\t"),
                        _ => None,
                    })
                    .collect();
                (style, text)
            })
            .collect()
    }

    fn all_options() -> ExportOptions {
        ExportOptions {
            docx: true,
            pdf: false,
            epub: true,
            markdown: true,
            paperback: false,
            paperback_pdf: true,
            trim: None,
            parts: None,
            scope: Scope::Whole,
        }
    }

    fn exports_with_empty_paragraphs(
        marks: &str,
        notes: bool,
    ) -> (String, Vec<(String, String)>, String) {
        let footnote = if notes {
            "\nThe tide came in[^a].\n\n[^a]: The dock was quiet.\n"
        } else {
            ""
        };
        let dir = tempfile::tempdir().unwrap();
        put(dir.path(), "novel.toml", "title = \"The Lantern\"\n");
        put(
            dir.path(),
            "manuscript/01-Chapter/01-Scene.md",
            &format!("The lamp was lit.\n{marks}\n#\nThere was a knock.\n{footnote}"),
        );
        let project = Project::load(dir.path()).unwrap();
        let files = export(&project, &all_options()).unwrap().files;
        let read = |suffix| {
            let path = files
                .iter()
                .find(|path| path.extension().is_some_and(|ext| ext == suffix))
                .unwrap();
            fs::read(path).unwrap()
        };
        let markdown = String::from_utf8(read("md")).unwrap();
        let word = docx_paragraphs(text_of(&unzip_bytes(&read("docx")), "word/document.xml"));
        let ebook = unzip_bytes(&read("epub"))
            .into_iter()
            .filter_map(|(_, bytes)| String::from_utf8(bytes).ok())
            .find(|text| text.contains("The lamp was lit."))
            .unwrap();
        (markdown, word, ebook)
    }

    fn assert_one_scene_break(notes: bool) {
        let (markdown, word, ebook) = exports_with_empty_paragraphs("# ", notes);
        let md = markdown.lines().filter(|line| *line == "\\#").count();
        let docx = word
            .iter()
            .filter(|(style, _)| style == "SceneBreak")
            .count();
        let epub = ebook.matches("class=\"break\"").count();
        assert_eq!([md, docx, epub], [1; 3], "Markdown, Word and EPUB");
    }

    #[test]
    fn empty_headings_do_not_print_as_scene_breaks() {
        assert_one_scene_break(false);
    }

    #[test]
    fn empty_headings_do_not_print_as_scene_breaks_with_footnotes() {
        assert_one_scene_break(true);
    }

    #[test]
    fn empty_aligned_paragraphs_do_not_stop_exporting() {
        let (markdown, word, ebook) =
            exports_with_empty_paragraphs("{.center} ## \n{.right} > \n{.right} > \\\n", false);
        let word = word
            .into_iter()
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join("\n");
        for text in [markdown, word, ebook] {
            let lamp = text.find("The lamp was lit.").unwrap();
            let knock = text.find("There was a knock.").unwrap();
            assert!(lamp < knock, "{text}");
        }
    }

    #[test]
    fn preflight_uses_export_scope_original_lines_and_selected_editions() {
        let d = book_dir("preflight-scope");
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md",
            "λ prose[^missing].\n\n%% TODO [^private] %%\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/01-Scene-One.md",
            "Later TODO marker.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/02-Cut.md",
            "---\ncompile: false\n---\n\nCut[^excluded].\n",
        );
        put(
            &d,
            "front-matter/01-Ebook/01-Copyright.md",
            "Ebook[^ebook].\n",
        );
        let p = Project::load(&d).unwrap();
        let opts = ExportOptions {
            docx: true,
            epub: false,
            markdown: false,
            scope: Scope::first(1),
            ..all_options()
        };
        let review = preflight(&p, &opts).unwrap();
        let report = review.report;
        assert_eq!(report.errors_count(), 1);
        assert_eq!(report.warnings_count(), 0);
        assert_eq!(report.issues[0].line, Some(1));
        assert!(report.issues[0].message.contains("missing"));
        let later = preflight(
            &p,
            &ExportOptions {
                scope: Scope::Chapters { from: 2, to: 2 },
                epub: true,
                ..opts
            },
        )
        .unwrap()
        .report;
        assert!(later.issues.iter().any(|i| i.message.contains("TODO")));
        assert!(later.issues.iter().any(|i| i.message.contains("ebook")));
        assert!(!later.issues.iter().any(|i| i.message.contains("missing")
            || i.message.contains("excluded")
            || i.message.contains("private")));
        let second_part = parts(&p)[1].0;
        let selected = preflight(
            &p,
            &ExportOptions {
                parts: Some(vec![second_part]),
                epub: false,
                scope: Scope::Whole,
                ..all_options()
            },
        )
        .unwrap();
        assert!(selected.report.is_clean());
        assert!(!d.join("exports").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn preflight_distinguishes_valid_footnotes_from_rich_export_support_and_refuses_limits() {
        let d = book_dir("preflight-rich-limit");
        let file = "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md";
        put(&d, file, "A claim[^a].\n\n[^a]: A real note.\n");
        let p = Project::load(&d).unwrap();
        let rich = preflight(
            &p,
            &ExportOptions {
                paperback: true,
                ..all_options()
            },
        )
        .unwrap();
        assert!(rich.report.is_clean());
        assert!(preflight(&p, &all_options()).unwrap().report.is_clean());
        let markdown = preflight(
            &p,
            &ExportOptions {
                docx: false,
                epub: false,
                markdown: true,
                ..all_options()
            },
        )
        .unwrap();
        assert!(markdown.report.is_clean());
        put(
            &d,
            file,
            &format!("Original {}", "x".repeat(2 * 1024 * 1024)),
        );
        let p = Project::load(&d).unwrap();
        assert!(
            preflight(&p, &all_options())
                .err()
                .unwrap()
                .to_string()
                .contains("no partial report")
        );
        assert!(!d.join("exports").exists());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn paperback_footnotes_become_page_footnotes_and_markdown_preserves_them() {
        let d = book_dir("footnote-export-guard");
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md",
            "A supported claim[^note].\n\n[^note]: A λ-rich footnote.\n",
        );
        let p = Project::load(&d).unwrap();
        let paperback = ExportOptions {
            paperback: true,
            ..all_options()
        };
        export(&p, &paperback).unwrap();

        let markdown_only = ExportOptions {
            docx: false,
            epub: false,
            markdown: true,
            ..all_options()
        };
        let out = export(&p, &markdown_only).unwrap();
        assert_eq!(out.files.len(), 1);
        let contents = fs::read_to_string(&out.files[0]).unwrap();
        assert!(contents.contains("claim[^note]"), "{contents}");
        assert!(
            contents.contains("[^note]: A λ-rich footnote."),
            "{contents}"
        );

        fs::remove_dir_all(&d).unwrap();
    }

    fn word_options() -> ExportOptions {
        ExportOptions {
            docx: true,
            epub: false,
            markdown: false,
            ..all_options()
        }
    }

    #[test]
    fn manuscript_docx_footnotes_are_real_related_parts_with_unique_references_and_public_content()
    {
        let d = book_dir("word-footnotes");
        let scene = "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md";
        let source = "---\ncustom: λ original\n---\n\nA \"*café[^a--b] remains italic*\" and cites it again[^a--b]. `[^code]` \\[^escaped]. `\"quoted -- code\"`\n\n#\n\nLater prose.\n\n[^a--b]: Public **bold** note. %% PRIVATE_SECRET %%\n\n    Second paragraph with [the source](https://example.invalid/reference--two).\n";
        put(&d, scene, source);
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/02-Scene-Two.md",
            "Another scene[^a--b].\n\n[^a--b]: Independent second-scene definition.\n",
        );
        let p = Project::load(&d).unwrap();
        let out = export(&p, &word_options()).unwrap();
        assert_eq!(out.files.len(), 1);
        assert_eq!(out.manuscript_footnotes, 3);
        let files = unzip(&fs::read(&out.files[0]).unwrap());
        let document = xml_doc(entry(&files, "word/document.xml")).unwrap();
        let ids: Vec<_> = document
            .descendants()
            .filter(|n| n.has_tag_name((W, "footnoteReference")))
            .map(|n| n.attribute((W, "id")).unwrap())
            .collect();
        assert_eq!(ids, vec!["1", "2", "3"]);
        let notes = xml_doc(entry(&files, "word/footnotes.xml")).unwrap();
        let rendered: Vec<_> = notes
            .descendants()
            .filter(|n| n.has_tag_name((W, "footnote")) && n.attribute((W, "type")).is_none())
            .collect();
        assert_eq!(rendered.len(), 3);
        for (note, id) in rendered.iter().zip(&ids) {
            assert_eq!(note.attribute((W, "id")), Some(*id));
            assert_eq!(
                note.descendants()
                    .filter(|n| n.has_tag_name((W, "footnoteRef")))
                    .count(),
                1
            );
        }
        assert!(
            rendered[0]
                .children()
                .filter(|n| n.has_tag_name((W, "p")))
                .count()
                >= 2
        );
        assert!(rendered[0].descendants().any(|n| n.has_tag_name((W, "b"))));
        let main = entry(&files, "word/document.xml");
        let foot = entry(&files, "word/footnotes.xml");
        assert!(!main.contains("Public") && !main.contains("Independent second-scene definition"));
        let visible = document
            .descendants()
            .filter(|n| n.has_tag_name((W, "t")))
            .filter_map(|n| n.text())
            .collect::<String>();
        assert!(
            visible.contains("[^code]") && visible.contains("[^escaped]"),
            "{visible}"
        );
        assert!(visible.contains("A “café remains italic”"), "{visible}");
        assert!(visible.contains("\"quoted -- code\""), "{visible}");
        for text in ["café", " remains italic"] {
            assert!(
                document
                    .descendants()
                    .filter(|n| n.has_tag_name((W, "r")))
                    .any(|r| r
                        .descendants()
                        .any(|n| n.has_tag_name((W, "t"))
                            && n.text().is_some_and(|t| t.contains(text)))
                        && r.descendants().any(|n| n.has_tag_name((W, "i")))),
                "emphasis must survive around a reference: {text}"
            );
        }
        assert!(main.contains("SceneBreak"));
        assert!(foot.contains("https://example.invalid/reference--two"));
        assert!(!foot.contains("PRIVATE_SECRET") && !main.contains("PRIVATE_SECRET"));
        assert!(entry(&files, "word/_rels/document.xml.rels").contains("relationships/footnotes"));
        assert!(entry(&files, "[Content_Types].xml").contains("wordprocessingml.footnotes+xml"));
        assert!(entry(&files, "word/settings.xml").contains("pageBottom"));
        assert!(entry(&files, "word/styles.xml").contains("FootnoteReference"));
        let md = export(
            &p,
            &ExportOptions {
                docx: false,
                markdown: true,
                ..word_options()
            },
        )
        .unwrap();
        let md = fs::read_to_string(&md.files[0]).unwrap();
        assert!(md.contains("\"*café[^a--b] remains italic*\""));
        assert!(md.contains("https://example.invalid/reference--two"));
        assert!(md.contains("`\"quoted -- code\"`"));
        assert_eq!(fs::read_to_string(d.join(scene)).unwrap(), source);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn markdown_paragraph_spacing_preserves_code_and_footnote_blocks() {
        let source = "First line.\nSecond line.[^note]\n\n```text\nalpha\nbeta\n```\n\n\
                      [^note]: first\n    continued\n";
        let expected = "First line.\n\nSecond line.[^note]\n\n```text\nalpha\nbeta\n```\n\n\
                        [^note]: first\n    continued";
        assert_eq!(md_paragraphs(source, &Pictures::default()), expected);
    }

    #[test]
    fn the_hyphen_of_an_item_stands_before_a_note_or_a_link_in_word() {
        let source = "- [^a] came first.\n- [](https://example.invalid/mill) came next.\n\n\
                      [^a]: A note.\n";
        let d = flat_book("hyphen-first", &[("Chapter-One", source)]);
        let (_, xml, ..) = docx_of(&d, &word_options());
        let doc = xml_doc(&xml).unwrap();
        let said: Vec<String> = doc
            .descendants()
            .filter(|n| n.has_tag_name((W, "p")))
            .map(|p| {
                p.descendants()
                    .filter_map(|n| match n.tag_name().name() {
                        "t" => n.text(),
                        "footnoteReference" => Some("*"),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        for want in [
            "- * came first.",
            "-  (https://example.invalid/mill) came next.",
        ] {
            assert!(said.iter().any(|p| p == want), "{want}: {said:?}");
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn footnote_markdown_and_docx_preserve_literal_code_urls_and_multiparagraph_notes() {
        let d = book_dir("footnote-literal-syntax-and-paragraphs");
        let scene = "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md";
        let source = "A claim[^a--b] with `\"literal -- code\"` and [source](https://example.invalid/source--two).\n\n[^a--b]: First note paragraph.\n\n    Second note paragraph.\n";
        put(&d, scene, source);
        let p = Project::load(&d).unwrap();

        let md_out = export(
            &p,
            &ExportOptions {
                docx: false,
                epub: false,
                markdown: true,
                ..all_options()
            },
        )
        .unwrap();
        let md = fs::read_to_string(&md_out.files[0]).unwrap();
        assert!(md.contains("A claim[^a--b]"), "{md}");
        assert!(md.contains("`\"literal -- code\"`"), "{md}");
        assert!(
            md.contains("[source](https://example.invalid/source--two)"),
            "{md}"
        );
        assert!(
            md.contains("[^a--b]: First note paragraph.\n\n    Second note paragraph."),
            "{md}"
        );

        let word_out = export(&p, &word_options()).unwrap();
        assert_eq!(word_out.manuscript_footnotes, 1);
        let files = unzip(&fs::read(&word_out.files[0]).unwrap());
        let doc = xml_doc(entry(&files, "word/document.xml")).unwrap();
        let body_text: String = doc
            .descendants()
            .filter(|n| n.has_tag_name((W, "t")))
            .filter_map(|n| n.text())
            .collect();
        assert!(body_text.contains("\"literal -- code\""), "{body_text}");
        assert!(
            body_text.contains("https://example.invalid/source--two"),
            "{body_text}"
        );

        let notes_doc = xml_doc(entry(&files, "word/footnotes.xml")).unwrap();
        let note_node = notes_doc
            .descendants()
            .find(|n| n.has_tag_name((W, "footnote")) && n.attribute((W, "id")) == Some("1"))
            .unwrap();
        let note_paras: Vec<String> = note_node
            .children()
            .filter(|n| n.has_tag_name((W, "p")))
            .map(|para| {
                para.descendants()
                    .filter(|n| n.has_tag_name((W, "t")))
                    .filter_map(|n| n.text())
                    .collect()
            })
            .collect();
        assert_eq!(
            note_paras,
            vec![
                " First note paragraph.".to_string(),
                "Second note paragraph.".to_string()
            ]
        );
        assert_eq!(fs::read_to_string(d.join(scene)).unwrap(), source);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn epub_footnotes_have_unique_same_file_round_trips_and_keep_literal_public_content() {
        let d = book_dir("epub-notes");
        let source = "\"A *claim*\"[^a--b] and again[^a--b].\n**A line\ncontinued** with `\"code -- unchanged\"` and [source](https://example.invalid/source--two).\n\n#\n\n[^a--b]: First café λ paragraph with *emphasis*. %% PRIVATE_SECRET %%\n\n    Second **note** paragraph.\n";
        let file = "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md";
        put(&d, file, source);
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/02-Scene-Two.md",
            "Another[^a--b].\n\n[^a--b]: Scene-local definition.\n",
        );
        put(
            &d,
            "front-matter/01-Ebook/01-Title.md",
            "Title[^a--b].\n\n[^a--b]: Front context.\n",
        );
        put(
            &d,
            "back-matter/01-Ebook/01-Afterword.md",
            "Afterword[^a--b].\n\n[^a--b]: Back context.\n",
        );
        let p = Project::load(&d).unwrap();
        let result = export(&p, &all_options()).unwrap();
        let files = unzip(
            &fs::read(
                result
                    .files
                    .iter()
                    .find(|p| p.extension().is_some_and(|e| e == "epub"))
                    .unwrap(),
            )
            .unwrap(),
        );
        let mut ids = std::collections::HashSet::new();
        let mut count = 0;
        for (file, _, text) in &files {
            if !file.ends_with(".xhtml") {
                continue;
            }
            let doc = xml_doc(text).unwrap();
            let mut local = std::collections::HashSet::new();
            for node in doc.descendants().filter(|n| n.is_element()) {
                if let Some(id) = node.attribute("id") {
                    assert!(local.insert(id), "duplicate id in {file}: {id}");
                    if id.starts_with("fn-") || id.starts_with("ref-") {
                        assert!(ids.insert(id.to_string()), "duplicate generated id: {id}");
                    }
                }
            }
            for node in doc
                .descendants()
                .filter(|n| matches!(n.attribute("role"), Some("doc-noteref" | "doc-backlink")))
            {
                let target = node
                    .attribute("href")
                    .unwrap()
                    .strip_prefix('#')
                    .expect("same-file target");
                assert!(local.contains(target), "missing target {target} in {file}");
                assert!(node.attribute("aria-label").is_some());
                if node.attribute("role") == Some("doc-noteref") {
                    count += 1;
                }
            }
            assert!(!text.contains("PRIVATE_SECRET"));
            if text.contains("Scene-local") {
                let notes: Vec<_> = doc
                    .descendants()
                    .filter(|n| n.attribute("role") == Some("doc-footnote"))
                    .collect();
                assert_eq!(notes.len(), 3);
                assert_eq!(
                    notes[0]
                        .children()
                        .filter(|n| n.has_tag_name(("http://www.w3.org/1999/xhtml", "p")))
                        .count(),
                    3
                );
                assert!(text.contains("“A <em>claim</em>”"), "{text}");
                assert!(
                    text.contains("<code>\"code -- unchanged\"</code>"),
                    "{text}"
                );
                assert!(text.contains("https://example.invalid/source--two"));
                assert!(
                    text.contains("<strong>A line</strong></p>\n<p><strong>continued</strong>"),
                    "{text}"
                );
                assert!(text.contains("class=\"break\""));
            }
        }
        assert_eq!(count, 5);
        assert_eq!(ids.len(), 10);
        assert_eq!(fs::read_to_string(d.join(file)).unwrap(), source);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn epub_validation_refuses_before_word_markdown_or_previous_outputs_change() {
        for (tag, source) in [
            ("missing", "Claim[^missing]."),
            ("duplicate", "Claim[^a].\n\n[^a]: One.\n\n[^a]: Two."),
            ("uncited", "Original.\n\n[^a]: Uncited."),
            ("nested", "Claim[^a].\n\n[^a]: See[^b].\n\n[^b]: Nested."),
            ("empty", "Claim[^a].\n\n[^a]: %% private %%"),
            ("list", "Claim[^a].\n\n[^a]: Note.\n\n    - A list"),
            ("html", "Claim[^a]. <span>raw</span>\n\n[^a]: Note."),
            ("image", "Claim[^a]. ![alt](missing.png)\n\n[^a]: Note."),
            (
                "table",
                "Claim[^a].\n\n[^a]: Note.\n\n| A | B |\n| --- | --- |\n| one | two |",
            ),
        ] {
            let d = book_dir(&format!("epub-refuse-{tag}"));
            // Ebook-only front matter catches ordering bugs: Word is valid,
            // but must not be written before EPUB validation fails.
            put(&d, "front-matter/01-Ebook/01-Title.md", source);
            let p = Project::load(&d).unwrap();
            assert!(export(&p, &all_options()).is_err(), "{tag}");
            assert!(!d.join("exports").exists(), "{tag}");
            put(&d, "exports/the-archive.epub", "old epub");
            put(&d, "exports/the-archive.md", "old markdown");
            assert!(export(&p, &all_options()).is_err(), "{tag}");
            assert_eq!(
                fs::read(d.join("exports/the-archive.epub")).unwrap(),
                b"old epub"
            );
            assert_eq!(
                fs::read(d.join("exports/the-archive.md")).unwrap(),
                b"old markdown"
            );
            assert_eq!(fs::read_dir(d.join("exports")).unwrap().count(), 2);
            fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn epub_footnote_limits_refuse_without_output_and_nonfootnoted_html_stays_legacy() {
        let mut renderer = epub_footnotes::Footnotes::default();
        let hyphen = typeset::SpacedHyphen::default();
        let ordinary = "Ordinary *prose*.\nAnother paragraph.";
        assert_eq!(
            renderer.scene(ordinary, hyphen).unwrap(),
            html_blocks(ordinary, &Pictures::default())
        );
        for source in [
            format!("Claim[^a].\n\n[^a]: {}", "x".repeat(64 * 1024 + 1)),
            format!("{}\n\n[^a]: Note.", "Claim[^a]. ".repeat(4097)),
            format!("{}\n\n[^a]: Note.", "x".repeat(2 * 1024 * 1024)),
            format!("{}\n\n[^a]: Note.", "[^a]".repeat(8193)),
            // Repetition expands a bounded definition past the rendered cap.
            format!(
                "{}\n\n[^a]: {}",
                "Claim[^a]. ".repeat(300),
                "x".repeat(64 * 1024 - 20)
            ),
        ] {
            let d = book_dir("epub-limit");
            put(&d, "front-matter/01-Ebook/01-Title.md", &source);
            let p = Project::load(&d).unwrap();
            let error = export(&p, &all_options()).unwrap_err().to_string();
            assert!(
                error.contains("exceeds") || error.contains("exceed"),
                "{error}"
            );
            assert!(!d.join("exports").exists());
            fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn manuscript_footnotes_refuse_unrenderable_source_before_any_companion_files_change() {
        for (tag, source) in [
            ("missing", "Claim[^a].\n"),
            ("duplicate", "Claim[^a].\n\n[^a]: First.\n\n[^A]: Second.\n"),
            ("unused", "Public prose.\n\n[^a]: Uncited source.\n"),
            (
                "nested",
                "Claim[^a].\n\n[^a]: Other[^b].\n\n[^b]: Nested note.\n",
            ),
            (
                "image",
                "Claim[^a]. ![picture](https://example.invalid/never-fetch.png)\n\n[^a]: Context.\n",
            ),
            (
                "list",
                "Claim[^a].\n\n[^a]:\n    - First item\n    - Second item\n",
            ),
            (
                "table",
                "Claim[^a].\n\n| Name | Value |\n| --- | --- |\n| Key | Brass |\n\n[^a]: Context.\n",
            ),
        ] {
            let d = book_dir(&format!("word-footnote-refusal-{tag}"));
            put(
                &d,
                "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md",
                source,
            );
            let p = Project::load(&d).unwrap();
            assert!(
                export(
                    &p,
                    &ExportOptions {
                        markdown: true,
                        ..word_options()
                    }
                )
                .is_err(),
                "{tag}"
            );
            assert!(
                !d.join("exports").exists(),
                "{tag}: refuse before making an output directory"
            );
            fs::remove_dir_all(&d).unwrap();
        }
    }

    #[test]
    fn manuscript_footnote_limits_preserve_previous_outputs() {
        for (tag, source, reason) in [
            (
                "large-scene",
                format!("{}[^a].\n\n[^a]: Context.\n", "x".repeat(2 * 1024 * 1024)),
                "2 MiB",
            ),
            (
                "large-definition",
                format!("Claim[^a].\n\n[^a]: {}\n", "x".repeat(64 * 1024 + 1)),
                "64 KiB",
            ),
            (
                "many-notes",
                format!("{}\n\n[^a]: Context.\n", "Claim[^a]. ".repeat(4097)),
                "4096",
            ),
        ] {
            let d = book_dir(&format!("word-footnote-limit-{tag}"));
            put(
                &d,
                "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md",
                &source,
            );
            put(&d, "exports/previous.md", "Previous original export.\n");
            let p = Project::load(&d).unwrap();
            let error = export(
                &p,
                &ExportOptions {
                    markdown: true,
                    ..word_options()
                },
            )
            .unwrap_err()
            .to_string();
            assert!(error.contains(reason), "{tag}: {error}");
            assert_eq!(
                fs::read_to_string(d.join("exports/previous.md")).unwrap(),
                "Previous original export.\n"
            );
            assert_eq!(fs::read_dir(d.join("exports")).unwrap().count(), 1);
            fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn footnote_export_guard_follows_compiled_scope_and_ignores_code_and_private_notes() {
        let d = book_dir("footnote-scope-guard");
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md",
            "Only chapter one has a reference[^a].\n\n[^a]: A definition.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/01-Scene-One.md",
            "A normal scene. `[^code]` \\[^escaped]. %% [^private]: hidden %%\n",
        );
        let p = Project::load(&d).unwrap();
        let opts = ExportOptions {
            scope: Scope::Chapters { from: 2, to: 2 },
            ..all_options()
        };
        assert!(
            export(&p, &opts).is_ok(),
            "excluded chapters, code, escapes and private notes do not block rich export"
        );
        assert!(
            export(
                &p,
                &ExportOptions {
                    paperback: true,
                    ..all_options()
                }
            )
            .is_ok(),
            "the footnoted chapter's notes become paperback footnotes"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn edition_specific_front_and_back_matter_are_checked_before_any_file_is_written() {
        let d = book_dir("footnote-editions");
        put(
            &d,
            "front-matter/01-Title.md",
            "Title[^front].\n\n[^front]: Context.\n",
        );
        let p = Project::load(&d).unwrap();
        let opts = ExportOptions {
            docx: true,
            epub: false,
            markdown: false,
            ..all_options()
        };
        let out = export(&p, &opts).unwrap();
        let files = unzip(&fs::read(&out.files[0]).unwrap());
        assert!(entry(&files, "word/footnotes.xml").contains("Context."));
        assert!(entry(&files, "word/document.xml").contains("footnoteReference"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn inline_markdown_becomes_runs() {
        let run = |text: &str, italic, bold| crate::prose::Run {
            text: text.into(),
            italic,
            bold,
        };
        assert_eq!(inline("plain"), vec![run("plain", false, false)]);
        assert_eq!(
            inline("a *b* _c_ **d** __e__"),
            vec![
                run("a ", false, false),
                run("b", true, false),
                run(" ", false, false),
                run("c", true, false),
                run(" ", false, false),
                run("d", false, true),
                run(" ", false, false),
                run("e", false, true),
            ]
        );
        assert_eq!(inline("***both***"), vec![run("both", true, true)]);
        assert_eq!(
            inline("**bold *and italic* too**"),
            vec![
                run("bold ", false, true),
                run("and italic", true, true),
                run(" too", false, true)
            ]
        );
        // Nothing to pair with, a lone multiplication sign, a snake_case
        // name, and escapes all stay as typed.
        assert_eq!(inline("5 * 3 = 15"), vec![run("5 * 3 = 15", false, false)]);
        assert_eq!(
            inline("an *unclosed star"),
            vec![run("an *unclosed star", false, false)]
        );
        assert_eq!(
            inline("snake_case_name"),
            vec![run("snake_case_name", false, false)]
        );
        assert_eq!(
            inline(r"\*not\* italic"),
            vec![run("*not* italic", false, false)]
        );
        // Smart quotes and dashes are just text.
        assert_eq!(
            inline("“Wait — *now*,” she said."),
            vec![
                run("“Wait — ", false, false),
                run("now", true, false),
                run(",” she said.", false, false)
            ]
        );
    }

    #[test]
    fn body_lines_become_blocks() {
        let body = "First.\n\n# A Heading\n#\n* * *\n> quoted\nLast.";
        assert_eq!(
            blocks(body),
            vec![
                Block::Para("First."),
                Block::Heading("A Heading"),
                Block::Break,
                Block::Break,
                Block::Quote(vec!["quoted"]),
                Block::Para("Last."),
            ]
        );
        assert_eq!(blocks("#hashtag"), vec![Block::Para("#hashtag")]);
    }

    /// Two verses and what is around them, as a writer types them.
    const POEM: &str = "She read it aloud.\n\n> The lamp is *low*,\n> the tide is high,\n\n\
        > and no one comes\n> to ask me why.\n\nThen she folded it.\n> Burn this.\nShe did.\n";
    const VERSES: [&str; 5] = [
        "The lamp is low,",
        "the tide is high,",
        "",
        "and no one comes",
        "to ask me why.",
    ];

    #[test]
    fn quoted_lines_that_stand_together_are_one_block() {
        assert_eq!(
            blocks(POEM),
            vec![
                Block::Para("She read it aloud."),
                Block::Quote(vec![
                    "The lamp is *low*,",
                    "the tide is high,",
                    "",
                    "and no one comes",
                    "to ask me why.",
                ]),
                Block::Para("Then she folded it."),
                Block::Quote(vec!["Burn this."]),
                Block::Para("She did."),
            ]
        );
        // The sign alone is an empty line too, and there is no gap before the
        // first line or after the last.
        for text in [
            "> a\n>\n> b",
            "\n>\n> a\n \n>  \n\n>b\n>\n",
            ">a\n\n\n> > b",
        ] {
            assert_eq!(
                blocks(text),
                vec![Block::Quote(vec!["a", "", "b"])],
                "{text:?}"
            );
        }
        assert_eq!(blocks(">\n\n>"), vec![]);
        assert_eq!(
            blocks("> a\n***\n> b\n# C\n> d"),
            vec![
                Block::Quote(vec!["a"]),
                Block::Break,
                Block::Quote(vec!["b"]),
                Block::Heading("C"),
                Block::Quote(vec!["d"]),
            ],
            "what stands between them parts them"
        );
        assert_eq!(
            blocks("> ## Lost at Sea\n> The *Mary Gray*"),
            vec![Block::Quote(vec!["Lost at Sea", "The *Mary Gray*"])],
            "a heading in a cutting has no signs in print"
        );
    }

    /// A poem in a scene keeps its lines and its verses in every format.
    #[test]
    fn a_poem_keeps_its_lines_and_its_verses() {
        let d = flat_book("poem", &[("Chapter-One", POEM)]);
        put(
            &d,
            "front-matter/01-Epigraph.md",
            "---\ncompile: true\n---\n\n> Low lamp,\n> high tide.\n>\n> *Old song*\n",
        );
        let p = Project::load(&d).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();

        let md = markdown(&b);
        assert!(
            md.contains(
                "She read it aloud.\n\n\
                 > The lamp is *low*,  \n> the tide is high,\n>\n\
                 > and no one comes  \n> to ask me why.\n\n\
                 Then she folded it.\n\n> Burn this.\n\nShe did.\n"
            ),
            "{md}"
        );

        // The manuscript: the same lines in the same style, and an empty one
        // between the verses.
        let quoted = |paragraphs: Vec<(String, String)>, style: &str| -> Vec<Vec<String>> {
            paragraphs
                .split(|(s, _)| s != style)
                .filter(|run| !run.is_empty())
                .map(|run| run.iter().map(|(_, text)| text.clone()).collect())
                .collect()
        };
        let (paragraphs, ..) = docx_of(&d, &all_options());
        let song = ["Low lamp,", "high tide.", "", "Old song"];
        let all = quoted(paragraphs, "Quote");
        assert!(all.contains(&VERSES.map(String::from).to_vec()), "{all:?}");
        assert!(all.contains(&vec!["Burn this.".to_string()]), "{all:?}");

        // The paperback: no space between lines of one block.
        let (files, fodt) = paperback_files(&p, None);
        let part = |name: &str| {
            let (_, bytes) = files.iter().find(|(n, _)| n == name).unwrap();
            String::from_utf8(bytes.clone()).unwrap()
        };
        let all = quoted(docx_paragraphs(&part("word/document.xml")), "BookQuote");
        assert!(all.contains(&VERSES.map(String::from).to_vec()), "{all:?}");
        assert!(all.contains(&song.map(String::from).to_vec()), "{all:?}");
        let styles = part("word/styles.xml");
        let quote = styles.split("w:styleId=\"BookQuote\"").nth(1).unwrap();
        let quote = quote.split("</w:style>").next().unwrap();
        assert!(quote.contains("<w:contextualSpacing/>"), "{quote}");
        let quote = fodt.split("style:name=\"BookQuote\"").nth(1).unwrap();
        let quote = quote.split("</style:style>").next().unwrap();
        assert!(
            quote.contains("style:contextual-spacing=\"true\""),
            "{quote}"
        );
        assert_eq!(
            fodt.matches("\"BookQuote\"></text:p>").count(),
            2,
            "one line for each gap"
        );

        // The ebook: one block, one paragraph for each line.
        let files = unzip_bytes(&epub(&b).unwrap());
        let chapter: String = (files.iter())
            .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
            .find(|text| text.contains("She read it aloud."))
            .unwrap();
        let flat: String = chapter.lines().map(str::trim).collect();
        assert!(
            flat.contains(
                "<blockquote><p>The lamp is <em>low</em>,</p><p>the tide is high,</p>\
                 <p class=\"gap\">and no one comes</p><p>to ask me why.</p></blockquote>"
            ),
            "{flat}"
        );
        assert!(flat.contains("<blockquote><p>Burn this.</p></blockquote>"));
        fs::remove_dir_all(&d).unwrap();
    }

    /// What comes out as a poem comes in as one: the manuscript, the
    /// paperback and the Markdown.
    const SIGNS: &str = "Bring:\n• A *lamp*\n• The key\nThen:\n1. Knock\n2. Wait\n\
                         {.center} THE END?\n{.right} 4 May\n- Hello, she said.\n\
                         Low \\\ntide.\n1984. That was the year.\nA stray one.\\";

    #[test]
    fn numbered_lists_in_exports_keep_dates_as_prose() {
        use pulldown_cmark::{Event, Parser, Tag};

        for noted in [false, true] {
            let source = format!(
                "24. December\n\n1. First\n\nA pause\n\n3. Oktober 1990\n\n2. Second\n\n1984. That was the year{}",
                if noted { "[^a]\n\n[^a]: A note." } else { "." },
            );
            let d = flat_book(&format!("numbered-lists-{noted}"), &[("First", &source)]);
            let p = Project::load(&d).unwrap();
            let b = book(&p, None, Scope::Whole).unwrap();
            let md = markdown(&b);
            let lists: Vec<_> = Parser::new(&md)
                .filter_map(|event| match event {
                    Event::Start(Tag::List(Some(n))) => Some(n),
                    _ => None,
                })
                .collect();
            let (word, ..) = docx_of(&d, &all_options());
            let (pages, _) = paperback_files(&p, None);
            let printed = docx_paragraphs(text_of(&pages, "word/document.xml"));
            let epub = unzip_bytes(&epub(&b).unwrap());
            let chapter = epub
                .iter()
                .filter_map(|(_, b)| std::str::from_utf8(b).ok())
                .find(|s| s.contains("December"))
                .unwrap();
            fs::remove_dir_all(d).unwrap();

            assert_eq!(lists, [1, 2], "{md}");
            for paragraphs in [&word, &printed] {
                for date in ["24. December", "3. Oktober 1990"] {
                    assert!(
                        paragraphs
                            .iter()
                            .any(|(style, s)| style != "ListItem" && s == date),
                        "{paragraphs:?}"
                    );
                }
                assert!(
                    paragraphs
                        .iter()
                        .any(|(style, s)| style == "ListItem" && s == "2.\tSecond"),
                    "{paragraphs:?}"
                );
            }
            assert!(chapter.contains(">24. December</p>"), "{chapter}");
            assert!(chapter.contains(">3. Oktober 1990</p>"), "{chapter}");
            assert!(
                chapter.contains("<p class=\"item\">2. Second</p>"),
                "{chapter}"
            );
        }
    }

    /// On the page a space before the number makes them words, and a scene
    /// loses its first spaces on the way out.
    #[test]
    fn a_number_behind_a_space_at_the_start_of_a_scene_stays_a_word() {
        for end in ["", "\n\nMore.[^a]\n\n[^a]: A note."] {
            for (words, item) in [("1. Low tide", false), ("1. Low tide", true)] {
                let space = if item { "\n" } else { "\n  " };
                let source = format!("{space}{words}{end}");
                let tag = format!("space-number-{}-{item}", end.len());
                let d = flat_book(&tag, &[("First", &source)]);
                let (word, ..) = docx_of(&d, &all_options());
                let p = Project::load(&d).unwrap();
                let md = markdown(&book(&p, None, Scope::Whole).unwrap());
                fs::remove_dir_all(d).unwrap();
                let (_, style) = (word.iter())
                    .map(|(style, said)| (said.replace('\t', " "), style))
                    .find(|(said, _)| said == words)
                    .unwrap_or_else(|| panic!("{word:?}"));
                assert_eq!(style == "ListItem", item, "{word:?}");
                assert_eq!(!md.contains("1\\. Low tide"), item, "{md}");
            }
        }
    }

    #[test]
    fn lists_sides_and_lines_are_read_from_a_scene() {
        assert_eq!(
            blocks(SIGNS),
            vec![
                Block::Para("Bring:"),
                Block::Item("•", "A *lamp*"),
                Block::Item("•", "The key"),
                Block::Para("Then:"),
                Block::Item("1.", "Knock"),
                Block::Item("2.", "Wait"),
                Block::Set(Side::Centre, "THE END?"),
                Block::Set(Side::Right, "4 May"),
                Block::Para("- Hello, she said."),
                Block::Para("Low \\\ntide."),
                Block::Para("1984. That was the year."),
                Block::Para("A stray one."),
            ]
        );
        // A poem in the middle of the page keeps the gap between its verses.
        assert_eq!(
            blocks("{.center} > a\n{.center} >\n{.center} > b\n{.center} # C\n{.center} ***"),
            vec![
                Block::Set(Side::Centre, "a"),
                Block::Set(Side::Centre, ""),
                Block::Set(Side::Centre, "b"),
                Block::Heading("C"),
                Block::Break,
            ]
        );
        assert_eq!(blocks("{.center} \nx"), vec![Block::Para("x")]);
        assert_eq!(blocks("a\\\n\nb"), vec![Block::Para("a"), Block::Para("b")]);
        assert_eq!(
            blocks("a\\\\\nb"),
            vec![Block::Para("a\\\\"), Block::Para("b")]
        );
        assert_eq!(blocks("a\\\nb\\\nc"), vec![Block::Para("a\\\nb\\\nc")]);
        assert_eq!(crate::notes::count_words("• a b\n{.center} c"), 3);
    }

    /// The same words and the same signs in a scene with a footnote and in one
    /// without, in every format.
    #[test]
    fn lists_sides_and_lines_reach_every_format() {
        let noted = format!("{SIGNS}\n\nNoted[^a].\n\n[^a]: A note.\n");
        for (tag, source) in [("signs", SIGNS), ("signs-noted", noted.as_str())] {
            let d = flat_book(tag, &[("Chapter-One", source)]);
            let p = Project::load(&d).unwrap();
            let b = book(&p, None, Scope::Whole).unwrap();
            let all = |words: &str| -> Vec<(String, String)> {
                [
                    ("Normal", "Bring:"),
                    ("ListItem", "•\tA lamp"),
                    ("ListItem", "•\tThe key"),
                    ("Normal", "Then:"),
                    ("ListItem", "1.\tKnock"),
                    ("ListItem", "2.\tWait"),
                    ("Centered", "THE END?"),
                    ("RightAligned", "4 May"),
                    ("Normal", "- Hello, she said."),
                    ("Normal", "Low tide."),
                    ("Normal", "1984. That was the year."),
                ]
                .map(|(style, text)| (style.replace("Normal", words), text.to_string()))
                .to_vec()
            };

            let (paragraphs, xml, ..) = docx_of(&d, &all_options());
            let at = paragraphs.iter().position(|p| p.1 == "Bring:").unwrap();
            assert_eq!(paragraphs[at..at + 11], all("Normal"), "{tag}");
            assert!(xml.contains("<w:br/>") && xml.contains("<w:tab/>"), "{tag}");

            let (files, fodt) = paperback_files(&p, None);
            let (_, bytes) = files
                .iter()
                .find(|(n, _)| n == "word/document.xml")
                .unwrap();
            let paragraphs = docx_paragraphs(std::str::from_utf8(bytes).unwrap());
            let at = paragraphs.iter().position(|p| p.1 == "Bring:").unwrap();
            let printed: Vec<_> = paragraphs[at + 1..at + 11]
                .iter()
                .map(|(style, text)| {
                    let style = style.replace("BodyFirst", "Body");
                    (style.replace("Centred", "Centered"), text.clone())
                })
                .collect();
            assert_eq!(printed, all("Body")[1..], "{tag}");
            assert!(fodt.contains("•<text:tab/>") && fodt.contains("Low <text:line-break/>"));

            let files = unzip_bytes(&epub(&b).unwrap());
            let chapter: String = (files.iter())
                .map(|(_, bytes)| String::from_utf8_lossy(bytes).to_string())
                .find(|text| text.contains("Bring:"))
                .unwrap();
            xml_doc(&chapter).unwrap();
            let flat = chapter.replace(['\n', '\r'], "").replace("<br />", "<br/>");
            assert!(
                flat.contains(
                    "<p class=\"first\">Bring:</p><p class=\"item\">• A <em>lamp</em></p>\
                     <p class=\"item\">• The key</p><p class=\"first\">Then:</p>\
                     <p class=\"item\">1. Knock</p><p class=\"item\">2. Wait</p>\
                     <p class=\"center\">THE END?</p><p class=\"right\">4 May</p>\
                     <p class=\"first\">- Hello, she said.</p><p>Low <br/>tide.</p>\
                     <p>1984. That was the year.</p><p>A stray one.</p>"
                ),
                "{tag}: {flat}"
            );

            let md = markdown(&b);
            assert!(
                md.contains(
                    "Bring:\n\n- A *lamp*\n- The key\n\nThen:\n\n1. Knock\n2. Wait\n\n\
                     <div align=\"center\">\n\nTHE END?\n\n</div>\n\n\
                     <div align=\"right\">\n\n4 May\n\n</div>\n\n- Hello, she said.\n\n\
                     Low \\\ntide.\n\n1984\\. That was the year.\n\n"
                ),
                "{tag}: {md}"
            );
            fs::remove_dir_all(&d).unwrap();
        }
    }

    /// The words of the printed pages, in order, without their spaces. The
    /// notes stand where they are called.
    fn typst_words(pages: &str) -> String {
        let mut out = String::new();
        for line in pages.lines().filter(|l| {
            let sets = ["#let ", "#set ", "#show ", "  ", "})", "}", "//"];
            !sets.iter().any(|s| l.starts_with(s))
        }) {
            let mut rest = line;
            while let Some(from) = rest.find('"') {
                let mut end = from + 1;
                while !rest[end..].starts_with('"') {
                    end += if rest[end..].starts_with('\\') { 2 } else { 1 };
                    while !rest.is_char_boundary(end) {
                        end += 1;
                    }
                }
                let named = rest[..from].trim_end().ends_with([':']);
                if !named && !rest[..from].ends_with("to: ") {
                    out.push_str(
                        &rest[from + 1..end]
                            .replace("\\\"", "\"")
                            .replace("\\\\", "\\"),
                    );
                }
                rest = &rest[end + 1..];
            }
        }
        out.replace(char::is_whitespace, "")
    }

    #[test]
    fn the_pages_typst_prints_say_what_the_word_files_say() {
        const LONG: &str = "\u{201c}*Never*,\u{201d} said Ida[^a], who had \u{201c}rowed\u{201d} \
            across twice that week and had no wish to do it a third time, not for him, not for \
            the harbour master and not for all the salt in the archive.";
        let source = format!(
            "{LONG}\n\n## A letter\n\n> Dear *Ida*,\n>\n> Come \"home\".\n\n{SIGNS}\n\n* * *\n\n\
             A path: C:\\\\salt and #hash $5 [x] @her \\<tag>.\n\n\
             [^a]: Not *the* Ida.\n\n    Another one.\n"
        );
        let d = flat_book(
            "typst-pages",
            &[("Chapter-One", &source), ("Chapter-Two", "Late.")],
        );
        for (classic, drop_cap) in [(false, false), (true, true)] {
            let mut p = Project::load(&d).unwrap();
            if classic {
                p.meta.manuscript.format = Format::Classic;
            }
            p.meta.paperback.drop_cap = drop_cap;
            let mut b = book(&p, None, Scope::Whole).unwrap();
            let word_says = |bytes: &[u8]| -> (String, String) {
                let files = unzip_bytes(bytes);
                let of = |name: &str| -> String {
                    let xml = text_of(&files, name);
                    let doc = xml_doc(xml).unwrap();
                    let words = doc.descendants().filter(|n| n.tag_name().name() == "t");
                    words
                        .filter_map(|n| n.text())
                        .collect::<String>()
                        .replace(char::is_whitespace, "")
                };
                (of("word/document.xml"), of("word/footnotes.xml"))
            };
            let check = |pages: &str, bytes: &[u8], what: &str| {
                let (words, note) = word_says(bytes);
                assert_eq!(note, "Not theIda.Anotherone.".replace(' ', ""), "{what}");
                let printed = typst_words(pages);
                assert!(printed.contains(&note), "{what}: {printed}");
                assert_eq!(printed.replacen(&note, "", 1), words, "{what}");
                if crate::pdf::has_typst() {
                    // It fails if Typst warns of anything. That the words are in the
                    // PDF too is for os/tests/test_printed_words.py to say.
                    // Where a project's exports go: the project is the folder above.
                    fs::create_dir_all(d.join("exports")).unwrap();
                    let pdf = d.join("exports").join(format!("{what}.pdf"));
                    crate::pdf::print(pages, &Pictures::default(), &pdf).unwrap();
                    assert!(fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
                }
            };
            let (bytes, notes, pages) = docx(&b).unwrap();
            assert_eq!(notes, 1);
            check(&pages, &bytes, "manuscript");

            b.front = front_pages(&p, Edition::Paperback);
            let print = crate::export_print::Print {
                layout: crate::export_print::Layout::from_meta(&p.meta.paperback),
                back: back_pages(&p, Edition::Paperback),
                meta: &p.meta.ebook,
            };
            let (bytes, _) = crate::export_print::paperback(&b, &print).unwrap();
            for small_caps in [true, false] {
                let face = crate::export_print::Face {
                    family: "Libertinus Serif".into(),
                    small_caps,
                };
                let pages = crate::export_print::typeset(&b, &print, &face).unwrap();
                check(&pages, &bytes, "paperback");
            }
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_line_that_starts_with_spaces_is_no_box_of_code_in_markdown() {
        let body = "\tShe ran.\n    She fell.\n\u{2003}She slept.\n    > Come home.";
        assert_eq!(
            md_paragraphs(body, &Pictures::default()),
            "She ran.\n\nShe fell.\n\nShe slept.\n\n> Come home."
        );
    }

    #[test]
    fn a_poem_comes_in_again_as_it_was() {
        let d = flat_book("poem-again", &[("Chapter-One", POEM)]);
        as_read(&d);
        let same = blocks(POEM);
        for (file, text) in brought_in_again(&d) {
            let body = &text[text.find("She read").expect(&file)..];
            let mut got = blocks(body);
            got.truncate(same.len());
            assert_eq!(got, same, "{file}:\n{text}");
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn xml_is_escaped() {
        assert_eq!(
            xml_escape("Tom & \"Jerry\" <b>’s</b>"),
            "Tom &amp; &quot;Jerry&quot; &lt;b&gt;’s&lt;/b&gt;"
        );
        assert_eq!(
            xml_escape("bell\u{7} form\u{c}feed"),
            "bell form feed",
            "XML 1.0 forbids these, and the words stay apart"
        );
        let look = Look::of(&Manuscript::default());
        assert!(docx_runs("<w:p> & *it*", &look).contains("&lt;w:p&gt; &amp; </w:t>"));
        assert_eq!(html_inline("a < b & *c*"), "a &lt; b &amp; <em>c</em>");
    }

    #[test]
    fn a_chapter_heading_only_adds_a_title_that_is_more_than_its_number() {
        assert_eq!(chapter_name("Chapter One"), None);
        assert_eq!(chapter_name("chapter twenty-seven"), None);
        assert_eq!(chapter_name("Chapter Twenty Seven"), None);
        assert_eq!(chapter_name("Chapter 12"), None);
        assert_eq!(chapter_name("Chapter XIV"), None);
        assert_eq!(chapter_name("Chapter"), None);
        assert_eq!(chapter_name("Chapter Seventeen"), None);
        assert_eq!(chapter_name("Chapter Two: The Lamp"), Some("The Lamp"));
        assert_eq!(chapter_name("Chapter 3 — Gravel"), Some("Gravel"));
        assert_eq!(chapter_name("The Long Road"), Some("The Long Road"));
        assert_eq!(chapter_name("Chapterhouse"), Some("Chapterhouse"));
        assert_eq!(chapter_name("Chapter Civil War"), Some("Chapter Civil War"));
    }

    #[test]
    fn the_running_header_is_surname_and_keyword() {
        assert_eq!(surname("Ada Quill"), "Quill");
        assert_eq!(surname("Martin Luther King Jr."), "King");
        assert_eq!(surname(""), "");
        assert_eq!(keyword("The Archive"), "ARCHIVE");
        assert_eq!(keyword("Of Mice and Men"), "MICE");
        assert_eq!(keyword("The"), "THE");
        assert_eq!(keyword(""), "UNTITLED");
    }

    #[test]
    fn file_names_come_from_the_title() {
        assert_eq!(slug("The Archive"), "the-archive");
        assert_eq!(slug("The Archive: Book One"), "the-archive-book-one");
        assert_eq!(slug("Of Mice & <Men>"), "of-mice-men");
        assert_eq!(slug("?!"), "book");
    }

    #[test]
    fn book_identifiers_are_stable_and_distinct() {
        let a = book_id("The Archive", "Ada Quill");
        assert_eq!(a, book_id("The Archive", "Ada Quill"));
        assert_ne!(a, book_id("The Archive", "Someone Else"));
        assert_ne!(book_id("ab", "c"), book_id("a", "bc"));
        assert!(
            a.starts_with("urn:uuid:") && a.len() == "urn:uuid:".len() + 36,
            "{a}"
        );
    }

    #[test]
    fn docx_has_its_parts_and_a_well_formed_document() {
        let d = book_dir("docx");
        let p = Project::load(&d).unwrap();
        let out = export(&p, &all_options()).unwrap();
        assert_eq!(out.files.len(), 3);
        let docx_path = d.join("exports/Quill_The-Archive_Manuscript.docx");
        assert!(
            out.files.contains(&docx_path),
            "Lastname_Title: {:?}",
            out.files
        );

        let files = unzip(&fs::read(&docx_path).unwrap());
        for part in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/_rels/document.xml.rels",
            "word/styles.xml",
            "word/settings.xml",
            "word/header1.xml",
            "docProps/core.xml",
            "docProps/app.xml",
        ] {
            xml_doc(entry(&files, part))
                .unwrap_or_else(|e| panic!("{part} is not well-formed: {e}"));
        }

        let doc = entry(&files, "word/document.xml");
        let paras = docx_paragraphs(doc);
        let has = |style: &str, text: &str| paras.iter().any(|(s, t)| s == style && t == text);
        assert!(
            paras[0].1.starts_with("Ada Quill") && paras[0].1.ends_with("about 100 words"),
            "{:?}",
            paras[0]
        );
        assert!(has("Title", "The Archive"), "title case, as typed");
        assert!(has("Centered", "by Ada Quill"));
        assert!(has("Heading1", "Act One") && has("Heading1", "Act Two"));
        assert!(
            has("Heading2", "Chapter One")
                && has("Heading2", "Chapter Two")
                && has("Heading2", "Chapter Three")
        );
        assert!(
            has("ChapterTitle", "The Long Road"),
            "a chapter's own title shows"
        );
        assert_eq!(
            paras.iter().filter(|(s, _)| s == "ChapterTitle").count(),
            1,
            "\"Chapter One\" isn't said twice"
        );
        assert!(has("SceneBreak", "#"));
        assert_eq!(
            paras.last().unwrap(),
            &("Centered".to_string(), "END".to_string())
        );
        assert!(has("Normal", "“Wait — now,” she said, & meant <it>."));
        assert!(doc.contains("<w:rPr><w:i/></w:rPr><w:t xml:space=\"preserve\">no</w:t>"));
        assert!(doc.contains("<w:rPr><w:b/></w:rPr><w:t xml:space=\"preserve\">now</w:t>"));
        assert!(!doc.contains("CUT MATERIAL") && !doc.contains("NOTES"));

        // A part shares its first chapter's page (Shunn): Act One a third of
        // the way down, Chapter One halfway. Chapter Two and Act Two open new
        // pages; Act One opens the book's section, so needs no break. The
        // title page is a section of its own, and the book's section carries
        // the header and numbers from 1.
        assert_eq!(doc.matches("<w:pageBreakBefore/>").count(), 2);
        let look = Look::of(&Manuscript::default());
        let at = |style: &str, text: &str| {
            paras
                .iter()
                .position(|(s, t)| s == style && t == text)
                .unwrap()
        };
        let blank = |range: std::ops::Range<usize>| {
            paras[range]
                .iter()
                .all(|(s, t)| s == "Blank" && t.is_empty())
        };
        let (act1, ch1, ch2) = (
            at("Heading1", "Act One"),
            at("Heading2", "Chapter One"),
            at("Heading2", "Chapter Two"),
        );
        assert!(
            blank(act1 - look.third..act1),
            "a part a third of the way down"
        );
        assert_eq!(ch1, act1 + look.half_more + 1, "its first chapter halfway");
        assert!(blank(act1 + 1..ch1));
        assert!(
            blank(ch2 - look.third..ch2),
            "a chapter a third of the way down its page"
        );
        assert_eq!(doc.matches("<w:sectPr>").count(), 2);
        assert!(doc.contains("<w:headerReference w:type=\"default\" r:id=\"rIdHeader\"/>"));
        assert!(doc.contains("<w:pgNumType w:start=\"1\"/>"));
        let header = entry(&files, "word/header1.xml");
        assert!(header.contains("Quill / ARCHIVE / "));
        assert!(header.contains(" PAGE "));
        assert!(entry(&files, "word/styles.xml").contains("Times New Roman"));

        assert_eq!(out.chapters, 3);
        assert_eq!(out.words, 33);
        // One page of words, the title page, three chapter openers, two acts.
        assert_eq!(out.pages, 1 + 1 + 3 + 2);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn epub_mimetype_comes_first_and_uncompressed() {
        let d = book_dir("epub");
        let p = Project::load(&d).unwrap();
        export(
            &p,
            &ExportOptions {
                docx: false,
                markdown: false,
                ..all_options()
            },
        )
        .unwrap();
        let raw = fs::read(d.join("exports/the-archive.epub")).unwrap();
        // A reader sniffs the type at a fixed offset: "mimetype" at byte 30,
        // its content straight after, no extra field in between.
        assert_eq!(&raw[30..38], b"mimetype");
        assert_eq!(&raw[38..58], b"application/epub+zip");

        let files = unzip(&raw);
        assert_eq!(files[0].0, "mimetype");
        assert_eq!(files[0].1, zip::CompressionMethod::Stored);
        assert_eq!(files[0].2, "application/epub+zip");
        assert!(
            files[1..]
                .iter()
                .all(|(_, m, _)| *m == zip::CompressionMethod::Deflated)
        );

        for (name, _, text) in &files {
            if [".xml", ".opf", ".ncx", ".xhtml"]
                .iter()
                .any(|ext| name.ends_with(ext))
            {
                xml_doc(text).unwrap_or_else(|e| panic!("{name} is not well-formed: {e}"));
            }
        }
        let opf = entry(&files, "OEBPS/content.opf");
        let id = book_id("The Archive", "Ada Quill");
        assert!(opf.contains(&format!(
            "<dc:identifier id=\"book-id\">{id}</dc:identifier>"
        )));
        assert!(opf.contains("<dc:language>en</dc:language>"));
        assert!(opf.contains("property=\"dcterms:modified\""));
        assert!(entry(&files, "OEBPS/toc.ncx").contains(&format!("content=\"{id}\"")));

        let ch1 = entry(&files, "OEBPS/chapter-01.xhtml");
        assert!(ch1.contains("<span class=\"number\">Chapter One</span></h2>"));
        assert!(ch1.contains("<p class=\"break\">* * *</p>"));
        assert!(ch1.contains("<em>no</em>"));
        assert!(ch1.contains("“Wait — <strong>now</strong>,” she said, &amp; meant &lt;it&gt;."));
        let ch3 = entry(&files, "OEBPS/chapter-03.xhtml");
        assert!(ch3.contains("<br/><span class=\"name\">The Long Road</span>"));
        assert!(ch3.contains("The road ran <em>on</em> and on."));
        assert!(entry(&files, "OEBPS/part-02.xhtml").contains("<h1>Act Two</h1>"));

        // The contents nest chapters under their acts.
        let nav = entry(&files, "OEBPS/nav.xhtml");
        let act_two = nav.find(">Act Two<").unwrap();
        assert!(
            nav[act_two..].contains(
                "<ol>\n<li><a href=\"chapter-03.xhtml\">Chapter Three: The Long Road</a>"
            )
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn scenes_marked_compile_false_are_left_out() {
        let d = book_dir("skip");
        let p = Project::load(&d).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();
        assert_eq!(b.skipped, 1);
        assert_eq!(b.scenes, 4);
        assert!(!markdown(&b).contains("CUT MATERIAL"));
        let files = unzip(&epub(&b).unwrap());
        assert!(files.iter().all(|(_, _, t)| !t.contains("CUT MATERIAL")));

        // A chapter whose every scene is cut isn't in the book and takes no
        // number: Chapter Three becomes Chapter Two.
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/01-Scene-One.md",
            "---\ncompile: false\n---\n\nGone.\n",
        );
        let p = Project::load(&d).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();
        assert_eq!(b.chapters, 2);
        assert!(
            markdown(&b).contains("## Chapter Two\n\n*The Long Road*\n\nThe road ran"),
            "{}",
            markdown(&b)
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn notes_and_tks_never_reach_any_export() {
        let d = book_dir("notes");
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/02-Scene-Two.md",
            "Gravel %% SECRETNOTE check the weather %% under her boots TK.\n\n\
             %%\nBLOCKNOTE across\nthree lines\n%%\n\n\
             She waited.\n",
        );
        put(
            &d,
            "front-matter/01-Title.md",
            "THE ARCHIVE %% FRONTNOTE %%\n",
        );
        let p = Project::load(&d).unwrap();

        // Counted as words: only the prose. Scene Two is 6 words, not 17.
        let two = p
            .nodes
            .iter()
            .find(|n| n.path.ends_with("02-Scene-Two.md"))
            .unwrap();
        assert_eq!(two.words(), 6);

        let b = book(&p, None, Scope::Whole).unwrap();
        let md = markdown(&b);
        for secret in ["SECRETNOTE", "BLOCKNOTE", "FRONTNOTE", "%%"] {
            assert!(!md.contains(secret), "{secret} reached the Markdown:\n{md}");
        }
        // A TK stays: a gap silently closed up is worse than one left showing.
        assert!(
            md.contains("Gravel under her boots TK.\n\nShe waited."),
            "{md}"
        );
        assert_eq!(b.tks.len(), 1);
        assert!(
            b.tks[0].starts_with("Chapter One, Scene Two: "),
            "{:?}",
            b.tks
        );

        let out = export(&p, &all_options()).unwrap();
        assert_eq!(out.tks.len(), 1, "the export says so too");
        let docx = unzip(&fs::read(d.join("exports/Quill_The-Archive_Manuscript.docx")).unwrap());
        let doc = entry(&docx, "word/document.xml");
        let paras = docx_paragraphs(doc);
        let text: String = paras
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        for secret in ["SECRETNOTE", "BLOCKNOTE", "FRONTNOTE", "%%"] {
            assert!(!text.contains(secret), "{secret} reached the DOCX");
        }
        assert!(paras.iter().any(|(_, t)| t == "Gravel under her boots TK."));
        // No empty paragraph where the block note was.
        let at = paras
            .iter()
            .position(|(_, t)| t == "Gravel under her boots TK.")
            .unwrap();
        assert_eq!(paras[at + 1].1, "She waited.");

        let epub = unzip(&fs::read(d.join("exports/the-archive.epub")).unwrap());
        for (name, _, text) in &epub {
            if name.ends_with(".xhtml") {
                xml_doc(text).unwrap_or_else(|e| panic!("{name} is not well-formed: {e}"));
            }
            for secret in ["SECRETNOTE", "BLOCKNOTE", "FRONTNOTE", "%%"] {
                assert!(!text.contains(secret), "{secret} reached {name}");
            }
        }
        assert!(entry(&epub, "OEBPS/chapter-01.xhtml").contains("Gravel under her boots TK."));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn review_export_requires_every_chapter() {
        let d = book_dir("unreadable-chapter");
        let mut p = Project::load(&d).unwrap();
        let ch = p
            .nodes
            .iter_mut()
            .find(|n| n.title == "Chapter One")
            .unwrap();
        ch.disk.unavailable = Some(crate::project::Unavailable::from_io(
            &std::io::ErrorKind::PermissionDenied.into(),
        ));
        assert!(export(&p, &all_options()).is_err());
    }

    #[test]
    fn review_export_refuses_lossy_prose() {
        let d = book_dir("lossy-prose");
        fs::write(
            d.join("manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md"),
            b"caf\xe9",
        )
        .unwrap();
        let p = Project::load(&d).unwrap();
        assert!(export(&p, &all_options()).is_err());
    }

    #[test]
    fn review_scoped_files_leave_the_full_export_alone() {
        let d = book_dir("scoped-files");
        let p = Project::load(&d).unwrap();
        let whole = export(&p, &all_options()).unwrap();
        let sample = export(
            &p,
            &ExportOptions {
                scope: Scope::Words(4),
                ..all_options()
            },
        )
        .unwrap();
        assert!(whole.files.iter().all(|file| !sample.files.contains(file)));
    }

    #[test]
    fn r2_text_numbers_need_earlier_chapters() {
        let d = book_dir("r2-numbers");
        let mut p = Project::load(&d).unwrap();
        let ch = p
            .nodes
            .iter_mut()
            .find(|n| n.title == "Chapter One")
            .unwrap();
        ch.children.clear();
        ch.disk.unavailable = Some(crate::project::Unavailable::from_io(
            &std::io::ErrorKind::PermissionDenied.into(),
        ));
        let out = export(
            &p,
            &ExportOptions {
                parts: Some(vec![parts(&p)[1].0]),
                ..all_options()
            },
        );
        fs::remove_dir_all(&d).unwrap();
        assert!(out.is_err());
    }
    #[test]
    fn a_quotation_that_begins_with_a_number_and_a_star_stays_words_in_markdown() {
        let s = "> 24.  * the rest";
        assert_eq!(
            md_paragraphs(s, &Pictures::default()),
            "> 24\\.  * the rest"
        );
    }

    /// A space and `Shift-Enter`: the page shows an empty line there, and no sign.
    #[test]
    fn an_empty_first_line_of_a_paragraph_prints_no_backslash() {
        let all = blocks(" \\\n1. The lamp\nOut");
        assert!(
            matches!(
                &all[..],
                [Block::Para("\\\n1. The lamp"), Block::Para("Out")]
            ),
            "{all:?}"
        );
        // At the top of a scene that space is no empty one.
        assert_eq!(trimmed("\n \\\n1. The lamp \n"), " \\\n1. The lamp");
        // Alone in a paragraph it is what was typed.
        assert!(matches!(
            &blocks("\\\nOut")[..],
            [Block::Para("\\"), Block::Para("Out")]
        ));
    }

    /// A backslash with spaces behind it, or alone behind a sign, is a word there.
    #[test]
    fn a_paragraph_goes_on_in_print_where_it_does_on_the_page() {
        let all = blocks("Low\\  \n{.right} tide.");
        assert!(
            matches!(
                &all[..],
                [Block::Para("Low\\"), Block::Set(Side::Right, "tide.")]
            ),
            "{all:?}"
        );
        let all = blocks("> \\\nOut");
        assert!(
            matches!(&all[..], [Block::Quote(_), Block::Para("Out")]),
            "{all:?}"
        );
        let all = blocks("{.right} \\\nOut");
        assert!(
            matches!(
                &all[..],
                [Block::Set(Side::Right, "\\"), Block::Para("Out")]
            ),
            "{all:?}"
        );
        let all = blocks("{.right} Low\\\n{.right} tide.\nOut");
        assert!(
            matches!(&all[..], [Block::Set(..), Block::Para("Out")]),
            "{all:?}"
        );
    }

    /// The Markdown file is in `exports`, one folder down from the pictures.
    #[test]
    fn a_picture_in_a_quotation_or_a_list_keeps_its_place_in_markdown() {
        let md = |s| md_paragraphs(s, &Pictures::default());
        assert_eq!(
            md("> Look:\n> ![Mill](pictures/mill.png)"),
            "> Look:  \n> ![Mill](../pictures/mill.png)"
        );
        assert_eq!(
            md("- One\n  - Two\n\n    ![Mill](pictures/mill.png)"),
            "- One\n  - Two\n\n    ![Mill](../pictures/mill.png)"
        );
        for code in [
            "> ```\n> ![Mill](pictures/mill.png)\n> ```",
            "```\n![Mill](pictures/mill.png)\n```",
        ] {
            assert_eq!(md(code), code);
        }
    }

    /// The page reads a sign behind a number as words, so the line stays whole.
    #[test]
    fn a_line_with_a_number_and_another_sign_is_not_parted_in_markdown() {
        for (s, out) in [
            ("4. * * *w3\n 2", "4\\. * * *w3\n\n2"),
            ("2. * * * and/or\n a<b", "2\\. * * * and/or\n\na<b"),
            ("4. <i>", "4\\. <i>"),
            ("> 1. w4\n> 1.  <i>", "> 1\\. w4  \n> 1\\.  <i>"),
            ("> 4. > - a\n> b", "> 4\\. > - a  \n> b"),
            // A heading has one line in Markdown.
            ("### w2, \\\n5. > w3\nw4", "### w2, 5. > w3\n\nw4"),
            ("### 5. w2", "### 5. w2"),
        ] {
            assert_eq!(md_paragraphs(s, &Pictures::default()), out, "{s:?}");
        }
        // The writer's own Markdown stays as it is.
        let s = "- One\n  - Two";
        assert_eq!(md_paragraphs(s, &Pictures::default()), s);
    }

    #[test]
    fn r3_text_quoted_list() {
        let s = "> - Outer\n>   - Inner";
        assert_eq!(md_paragraphs(s, &Pictures::default()), s);
    }

    #[test]
    fn r2_text_quoted_code_stays_literal() {
        let s = "> ```text\n> # literal\n> ```";
        assert_eq!(md_paragraphs(s, &Pictures::default()), s);
        for fence in ["```", "~~~"] {
            let s = format!("> {fence}\n> # literal\n> C:\\mill\\\n> ## two\n> {fence}\n> # Said");
            let all = blocks(&s);
            let [Block::Quote(lines)] = &all[..] else {
                panic!("{all:?}")
            };
            let said = [fence, "# literal", "C:\\mill\\", "## two", fence, "Said"];
            assert_eq!(lines[..], said);
        }
    }

    /// "1." in italics is a word, and the page shows it as one.
    #[test]
    fn a_dot_in_italics_or_a_link_is_no_item_beside_a_footnote() {
        for words in [
            "*• First*",
            "**• First**",
            "[• First](https://example.invalid/a)",
        ] {
            let text = format!("{words}\n\n• Second\n\nNoted[^a].\n\n[^a]: A note.\n");
            let d = flat_book("dot-in-italics", &[("Chapter-One", &text)]);
            let p = Project::load(&d).unwrap();
            let out = export(&p, &all_options()).unwrap();
            let docx = out.files.iter().find(|f| f.extension().unwrap() == "docx");
            let files = unzip_bytes(&fs::read(docx.unwrap()).unwrap());
            let xml = text_of(&files, "word/document.xml");
            fs::remove_dir_all(&d).unwrap();
            assert_eq!(xml.matches("\"ListItem\"").count(), 1, "{words}: {xml}");
            assert!(xml.contains("• First"), "{words}: {xml}");
        }
    }

    #[test]
    fn choosing_parts_keeps_the_books_own_chapter_numbers() {
        let d = book_dir("parts");
        let p = Project::load(&d).unwrap();
        let acts = parts(&p);
        assert_eq!(
            acts.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>(),
            ["Act One", "Act Two"]
        );

        let only_two = ExportOptions {
            parts: Some(vec![acts[1].0]),
            ..all_options()
        };
        let out = export(&p, &only_two).unwrap();
        assert_eq!(out.chapters, 1);
        assert_eq!(out.words, 6);

        let md = fs::read_to_string(d.join("exports/the-archive_Act-Two.md")).unwrap();
        assert!(md.contains("# ACT TWO\n\n\n## Chapter Three\n"), "{md}");
        assert!(!md.contains("ACT ONE") && !md.contains("Chapter One") && !md.contains("Gravel"));
        // The title page always gives the whole book's count.
        assert_eq!(book(&p, None, Scope::Whole).unwrap().total, 33);
        assert_eq!(
            book(&p, Some(&[acts[1].0]), Scope::Whole).unwrap().total,
            33
        );

        let docx_file =
            unzip(&fs::read(d.join("exports/Quill_The-Archive_Manuscript_Act-Two.docx")).unwrap());
        let paras = docx_paragraphs(entry(&docx_file, "word/document.xml"));
        let headings: Vec<&str> = paras
            .iter()
            .filter(|(s, _)| s.starts_with("Heading"))
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(headings, ["Act Two", "Chapter Three"]);

        let files = unzip(&fs::read(d.join("exports/the-archive_Act-Two.epub")).unwrap());
        assert!(files.iter().any(|(n, _, _)| n == "OEBPS/chapter-03.xhtml"));
        assert!(!files.iter().any(|(n, _, _)| n == "OEBPS/chapter-01.xhtml"));

        // Something that isn't a part, or nothing at all, is refused.
        let chapter = p
            .nodes
            .iter()
            .position(|n| n.title == "Chapter One")
            .unwrap();
        assert!(
            export(
                &p,
                &ExportOptions {
                    parts: Some(vec![chapter]),
                    ..all_options()
                }
            )
            .is_err()
        );
        assert!(
            export(
                &p,
                &ExportOptions {
                    parts: Some(vec![]),
                    ..all_options()
                }
            )
            .is_err()
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn front_matter_replaces_the_generated_title_page() {
        let d = book_dir("front");
        put(
            &d,
            "front-matter/01-title.md",
            "Ada Quill\n\n# The Archive\n\nA *novel*\n",
        );
        put(&d, "front-matter/02-dedication.md", "For Wren.\n");
        let p = Project::load(&d).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();
        assert_eq!(b.front.len(), 2);

        let files = unzip(&docx(&b).unwrap().0);
        let paras = docx_paragraphs(entry(&files, "word/document.xml"));
        assert!(
            !paras.iter().any(|(s, _)| s == "Title"),
            "no generated title"
        );
        assert_eq!(paras[0].1, "\tabout 100 words");
        assert!(
            paras
                .iter()
                .any(|(s, t)| s == "Centered" && t == "The Archive")
        );
        assert!(
            paras
                .iter()
                .any(|(s, t)| s == "Unindented" && t == "For Wren.")
        );

        let files = unzip(&epub(&b).unwrap());
        assert!(entry(&files, "OEBPS/front-1.xhtml").contains("<h3>The Archive</h3>"));
        assert!(files.iter().all(|(n, _, _)| n != "OEBPS/title.xhtml"));
        assert_eq!(pages(&b), 2 + 1 + 3 + 2);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_template_book_exports_only_what_is_written() {
        let d =
            std::env::temp_dir().join(format!("grimoire-export-template-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        crate::project::scaffold(&d).unwrap();
        let p = Project::load(&d).unwrap();
        assert_eq!(parts(&p).len(), 3);
        // Nothing written: nothing to export, said plainly.
        let err = export(&p, &all_options()).unwrap_err().to_string();
        assert!(err.contains("nothing written"), "{err}");

        // One scene written in Chapter Two: one chapter, no blank pages for
        // the other twenty-six, no stray scene breaks, and it's Chapter One.
        let two = d.join("manuscript/01-Part-One/02-Chapter-Two/02-Scene-Two.md");
        let text = fs::read_to_string(&two).unwrap();
        fs::write(&two, format!("{text}\nThe only words so far.\n")).unwrap();
        let p = Project::load(&d).unwrap();
        let out = export(&p, &all_options()).unwrap();
        assert_eq!(out.chapters, 1);
        assert_eq!(
            out.empty,
            80 + 26 + 2,
            "80 empty scenes, 26 chapters, 2 parts"
        );
        let docx = unzip(&fs::read(&out.files[0]).unwrap());
        let paras = docx_paragraphs(entry(&docx, "word/document.xml"));
        let headings: Vec<&str> = paras
            .iter()
            .filter(|(s, _)| s.starts_with("Heading"))
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(headings, ["Part One", "Chapter One"]);
        assert!(!paras.iter().any(|(s, _)| s == "SceneBreak"));
        fs::remove_dir_all(&d).unwrap();
    }

    /// `grimoire compile` and a Markdown export write the same manuscript.
    #[test]
    fn compile_writes_the_shunn_markdown() {
        let d = book_dir("compile");
        let p = Project::load(&d).unwrap();
        let expected = concat!(
            "Ada Quill  \n\nabout 100 words\n\n# The Archive\n\nby Ada Quill\n\n",
            "\n# ACT ONE\n\n",
            "\n## Chapter One\n\n",
            "The building had *no* windows on the north face.\n\n“Wait — **now**,” she said, & meant <it>.\n",
            "\n\\#\n\n",
            "Gravel under her boots.\n",
            "\n## Chapter Two\n\nA lamp at the far end.\n",
            "\n# ACT TWO\n\n",
            "\n## Chapter Three\n\n*The Long Road*\n\nThe road ran _on_ and on.\n",
            "\nEND\n",
        );
        let c = crate::manuscript::compile(&p).unwrap();
        assert_eq!(c.path, d.join("the-archive-manuscript.md"));
        assert_eq!(fs::read_to_string(&c.path).unwrap(), expected);
        assert_eq!((c.words, c.chapters, c.scenes, c.skipped), (33, 3, 4, 1));
        assert_eq!(markdown(&book(&p, None, Scope::Whole).unwrap()), expected);
        fs::remove_dir_all(&d).unwrap();
    }

    /// What an editor wrote in the exported file is somebody's work.
    #[test]
    fn a_file_somebody_worked_in_steps_aside() {
        let d = book_dir("worked-in");
        let p = Project::load(&d).unwrap();
        let opts = ExportOptions {
            markdown: true,
            ..Default::default()
        };
        let everything = || -> Vec<(String, Vec<u8>)> {
            let mut all: Vec<_> = fs::read_dir(d.join("exports"))
                .unwrap()
                .chain(fs::read_dir(&d).unwrap())
                .map(|e| e.unwrap().path())
                .filter(|f| f.is_file())
                .map(|f| {
                    let name = f.file_name().unwrap().to_string_lossy().to_string();
                    (name, fs::read(&f).unwrap())
                })
                .collect();
            all.sort();
            all
        };
        let made = export(&p, &opts).unwrap().files;
        let map = crate::manuscript::compile(&p).unwrap().path;
        for (n, file) in made.iter().chain([&map]).enumerate() {
            fs::write(file, format!("Comment {n}: cut the lamp.")).unwrap();
        }
        let kept = export(&p, &opts).unwrap().kept;
        assert_eq!(kept.len(), made.len());
        let day = chrono::Local::now().format("%Y-%m-%d");
        let aside = |file: &Path| {
            let (stem, ext) = (file.file_stem().unwrap(), file.extension().unwrap());
            let (stem, ext) = (stem.to_string_lossy(), ext.to_string_lossy());
            file.with_file_name(format!("{stem} (changed {day}).{ext}"))
        };
        assert_eq!(kept, made.iter().map(|f| aside(f)).collect::<Vec<_>>());
        let c = crate::manuscript::compile(&p).unwrap();
        assert_eq!((&c.path, c.kept), (&map, Some(aside(&map))));
        for n in 0..=made.len() {
            let words = format!("Comment {n}: cut the lamp.");
            assert!(
                everything().iter().any(|(_, b)| b == words.as_bytes()),
                "gone: {words}"
            );
        }
        // As Grimoire left them now, so they're made new in their place.
        let all = everything();
        let rewritten = |words: &str| {
            let scene = "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md";
            fs::write(d.join(scene), words).unwrap();
            Project::load(&d).unwrap()
        };
        let p = rewritten("Other words now.\n");
        assert_eq!(export(&p, &opts).unwrap().kept, Vec::<PathBuf>::new());
        assert_eq!(crate::manuscript::compile(&p).unwrap().kept, None);
        let now = everything();
        let names = |all: &[(String, Vec<u8>)]| all.iter().map(|f| f.0.clone()).collect::<Vec<_>>();
        assert_eq!(names(&now), names(&all), "nothing more in the folder");
        assert_ne!(now, all);
        // Changed twice on one day; and a list that is gone keeps them all.
        fs::write(&map, "Once more.").unwrap();
        let again = crate::manuscript::compile(&p).unwrap().kept.unwrap();
        assert!(
            again
                .to_string_lossy()
                .ends_with(&format!("(changed {day}, 2).md"))
        );
        assert_eq!(fs::read_to_string(again).unwrap(), "Once more.");
        fs::remove_file(d.join(".grimoire/made.txt")).unwrap();
        // (Word files and ebooks have the time in them, this one hasn't.)
        let same = crate::manuscript::compile(&p).unwrap();
        assert_eq!(same.kept, None, "nothing new in it");
        fs::remove_file(d.join(".grimoire/made.txt")).unwrap();
        let p = rewritten("And other words again.\n");
        assert_eq!(export(&p, &opts).unwrap().kept.len(), made.len());
        fs::remove_dir_all(&d).unwrap();
    }

    // ── the submission manuscript (Shunn's modern format) ──

    fn set_look(d: &Path, extra: &str) {
        let toml = d.join("novel.toml");
        let mut text = fs::read_to_string(&toml).unwrap();
        text.push_str(extra);
        fs::write(toml, text).unwrap();
    }

    fn docx_of(d: &Path, opts: &ExportOptions) -> (Vec<(String, String)>, String, String, String) {
        let p = Project::load(d).unwrap();
        let out = export(&p, opts).unwrap();
        let path = out
            .files
            .iter()
            .find(|f| f.extension().is_some_and(|e| e == "docx"))
            .unwrap();
        let files = unzip(&fs::read(path).unwrap());
        let doc = entry(&files, "word/document.xml").to_string();
        (
            docx_paragraphs(&doc),
            doc,
            entry(&files, "word/styles.xml").to_string(),
            entry(&files, "word/header1.xml").to_string(),
        )
    }

    #[test]
    fn the_title_page_has_the_contact_block_and_the_title_as_typed() {
        let d = book_dir("titlepage");
        set_look(
            &d,
            "\n[contact]\nlegal_name = \"Adaline Quill\"\naddress = [\"12 Harbour Road\", \"Seaport\"]\n\
             phone = \"555-0100\"\nemail = \"ada@example.com\"\nagent = [\"Sam Lee, Lee Literary\"]\n",
        );
        let (paras, doc, styles, header) = docx_of(&d, &all_options());
        let lines: Vec<&str> = paras
            .iter()
            .take_while(|(s, _)| s == "TitlePageLine")
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(
            lines,
            [
                "Adaline Quill\tabout 100 words",
                "12 Harbour Road",
                "Seaport",
                "555-0100",
                "ada@example.com",
                "",
                "Sam Lee, Lee Literary"
            ],
            "legal name and word count on one line (a right tab between), then the rest"
        );
        let title = paras.iter().position(|(s, _)| s == "Title").unwrap();
        assert_eq!(paras[title].1, "The Archive", "title case, as typed");
        assert_eq!(paras[title + 1], ("Centered".into(), "by Ada Quill".into()));
        // Halfway down: the space before the title makes up what the block
        // above didn't take (4.5 inches from the top margin in all).
        assert!(
            doc.contains(&format!("<w:spacing w:before=\"{}\"/>", 6480 - 7 * 276)),
            "{doc}"
        );
        // Shunn's modern defaults.
        assert!(styles.contains("w:ascii=\"Times New Roman\""));
        assert!(styles.contains("w:line=\"480\""));
        assert!(styles.contains("<w:ind w:firstLine=\"720\"/>"));
        assert!(doc.contains("<w:pgSz w:w=\"12240\" w:h=\"15840\"/>"));
        assert!(
            header.contains("Quill / ARCHIVE / "),
            "the byline's surname"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_classic_format_is_courier_on_a4_with_underlines_and_typewriter_marks() {
        let d = book_dir("classic");
        set_look(
            &d,
            "\n[manuscript]\nformat = \"classic\"\npaper = \"a4\"\nspacing = \"1.5\"\n\
             chapter_heading = \"caps\"\nfirst_paragraph = \"flush\"\nending = \"THE END\"\n\
             header_keyword = \"Archive Book\"\n",
        );
        let (paras, doc, styles, header) = docx_of(&d, &all_options());
        assert!(styles.contains("w:ascii=\"Courier New\""));
        assert!(!styles.contains("Times New Roman"));
        assert!(styles.contains("w:line=\"360\""));
        assert!(doc.contains("<w:pgSz w:w=\"11906\" w:h=\"16838\"/>"));
        assert!(doc.contains("<w:u w:val=\"single\"/>") && !doc.contains("<w:i/>"));
        assert!(
            paras
                .iter()
                .any(|(_, t)| t == "\"Wait -- now,\" she said, & meant <it>."),
            "straight quotes and a double hyphen: {paras:?}"
        );
        let has = |style: &str, text: &str| paras.iter().any(|(s, t)| s == style && t == text);
        assert!(
            has("Title", "THE ARCHIVE"),
            "capitals on the typewriter page"
        );
        assert!(has("Heading2", "CHAPTER ONE"));
        let ch1 = paras.iter().position(|(_, t)| t == "CHAPTER ONE").unwrap();
        assert_eq!(paras[ch1 + 1].0, "Unindented", "flush after the heading");
        assert_eq!(paras.last().unwrap().1, "THE END");
        assert!(header.contains("Quill / Archive Book / "));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn book_typography_reaches_every_format() {
        let d = book_dir("typography");
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/02-Scene-Two.md",
            "\"Hi,\" she said -- 'tis the '90s... and 'yes,' he said - finally.\n",
        );
        let want = "“Hi,” she said—’tis the ’90s… and ‘yes,’ he said—finally.";
        let (paras, ..) = docx_of(&d, &all_options());
        assert!(paras.iter().any(|(_, t)| t == want), "{paras:?}");
        let p = Project::load(&d).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();
        assert!(markdown(&b).contains(want));
        let files = unzip(&epub(&b).unwrap());
        assert!(entry(&files, "OEBPS/chapter-01.xhtml").contains(want));
        // The words on disk are never touched.
        assert!(
            fs::read_to_string(d.join("manuscript/01-Act-One/01-Chapter-One/02-Scene-Two.md"))
                .unwrap()
                .contains("\"Hi,\" she said --")
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_prologue_keeps_its_own_heading_and_takes_no_number() {
        let d = book_dir("prologue");
        put(
            &d,
            "manuscript/01-Act-One/00-Prologue/01-Fire.md",
            "The archive burned.\n",
        );
        let (paras, ..) = docx_of(&d, &all_options());
        let headings: Vec<&str> = paras
            .iter()
            .filter(|(s, _)| s == "Heading2")
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(
            headings,
            ["Prologue", "Chapter One", "Chapter Two", "Chapter Three"]
        );
        let p = Project::load(&d).unwrap();
        let files = unzip(&epub(&book(&p, None, Scope::Whole).unwrap()).unwrap());
        let (_, _, prologue) = files
            .iter()
            .find(|(n, _, _)| n.contains("prologue-"))
            .expect("a prologue file");
        assert!(prologue.contains("epub:type=\"prologue\""));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_scene_break_only_sits_between_two_written_scenes() {
        let d = book_dir("breaks");
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/02-Scene-Two.md",
            "%% only a note %%\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/03-Scene-Three.md",
            "Rain again.\n",
        );
        let (paras, ..) = docx_of(&d, &all_options());
        let one = paras.iter().position(|(_, t)| t == "Chapter One").unwrap();
        let two = paras.iter().position(|(_, t)| t == "Chapter Two").unwrap();
        let breaks = paras[one..two]
            .iter()
            .filter(|(s, _)| s == "SceneBreak")
            .count();
        assert_eq!(breaks, 1, "one break, between the two scenes with words");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_sample_is_the_chapters_or_words_asked_for_with_the_whole_books_count() {
        let d = book_dir("sample");
        put(
            &d,
            "manuscript/01-Act-One/00-Prologue/01-Fire.md",
            "The archive burned the year she was born.\n",
        );
        let p = Project::load(&d).unwrap();
        let headings = |b: &Book| -> Vec<String> {
            b.pieces
                .iter()
                .filter_map(|p| match p {
                    Piece::Chapter { number, title, .. } => {
                        Some(chapter_heading(*number, title, ChapterHeading::Words).0)
                    }
                    _ => None,
                })
                .collect()
        };
        let whole = book(&p, None, Scope::Whole).unwrap();
        assert!(whole.to_the_end);

        let first = book(&p, None, Scope::first(1)).unwrap();
        assert_eq!(headings(&first), ["Prologue", "Chapter One"]);
        assert_eq!(
            first.total, whole.total,
            "the title page counts the whole book"
        );
        assert!(!first.to_the_end, "a sample doesn't say END");

        let middle = book(&p, None, Scope::Chapters { from: 2, to: 3 }).unwrap();
        assert_eq!(headings(&middle), ["Chapter Two", "Chapter Three"]);

        // Words: whole scenes until the count is reached.
        let words = book(&p, None, Scope::Words(12)).unwrap();
        assert_eq!(headings(&words), ["Prologue", "Chapter One"]);
        assert!(words.words >= 12 && words.words < whole.words);

        let out = export(
            &p,
            &ExportOptions {
                scope: Scope::first(1),
                ..all_options()
            },
        )
        .unwrap();
        assert!(
            out.files.iter().any(
                |f| f.ends_with("Quill_The-Archive_Manuscript_Chapters-1-1.docx")
                    || f.ends_with("Quill_The-Archive_Manuscript_Chapter-1.docx")
            ),
            "{:?}",
            out.files
        );
        let md = markdown(&first);
        assert!(!md.contains("\nEND"), "{md}");
        assert!(book(&p, None, Scope::Chapters { from: 3, to: 1 }).is_err());
        assert!(book(&p, None, Scope::Words(0)).is_err());
        fs::remove_dir_all(&d).unwrap();
    }
    // ── reader editions: EPUB extras and the paperback ────────────────

    /// Every entry of a zip, text or not.
    fn unzip_bytes(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        (0..z.len())
            .map(|i| {
                let mut f = z.by_index(i).unwrap();
                let mut b = Vec::new();
                f.read_to_end(&mut b).unwrap();
                (f.name().unwrap().to_string(), b)
            })
            .collect()
    }

    fn text_of<'a>(files: &'a [(String, Vec<u8>)], name: &str) -> &'a str {
        let b = &files
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("{name} is missing"))
            .1;
        std::str::from_utf8(b).unwrap()
    }

    /// The test book, plus what a reader edition carries: `[ebook]` details,
    /// a cover, and back matter for each edition and for both.
    fn reader_book(tag: &str) -> PathBuf {
        let d = book_dir(tag);
        let toml = fs::read_to_string(d.join("novel.toml")).unwrap();
        fs::write(
            d.join("novel.toml"),
            format!(
                "{toml}\n[ebook]\nlanguage = \"en-GB\"\npublisher = \"Lantern & Tide\"\n\
                 isbn = \"978-1-4028-9462-6\"\ndescription = \"Ledgers move.\"\n\
                 subjects = [\"Fiction\"]\nseries = \"The Tide Ledgers\"\nseries_number = 2\n\n\
                 [paperback]\ntrim = \"6x9\"\nornament = \"⁂\"\n"
            ),
        )
        .unwrap();
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        jpeg.extend_from_slice(b"not really pixels, but it starts like a JPEG");
        fs::write(d.join("cover.jpg"), &jpeg).unwrap();
        put(
            &d,
            "back-matter/02-Ebook/01-About.md",
            "---\ncompile: true\n---\n\n# About the Author\n\nAda lives by the sea.\n",
        );
        put(
            &d,
            "back-matter/01-Paperback/01-Colophon.md",
            "---\ncompile: true\n---\n\n# Colophon\n\nSet in Garamond.\n",
        );
        put(
            &d,
            "back-matter/03-Also-By.md",
            "---\ncompile: true\n---\n\n# Also by Ada Quill\n\nThe Tide.\n",
        );
        put(
            &d,
            "back-matter/02-Ebook/02-Draft.md",
            "---\ncompile: false\n---\n\n# Not yet\n\nNever ships.\n",
        );
        d
    }

    #[test]
    fn the_epub_has_a_cover_a_contents_page_metadata_and_back_matter() {
        let d = reader_book("reader-epub");
        let p = Project::load(&d).unwrap();
        let opts = ExportOptions {
            docx: false,
            epub: true,
            ..ExportOptions::default()
        };
        let out = export(&p, &opts).unwrap();
        let files = unzip_bytes(&fs::read(&out.files[0]).unwrap());
        for (name, bytes) in &files {
            if name.ends_with(".xhtml") || name.ends_with(".opf") || name.ends_with(".ncx") {
                let text = std::str::from_utf8(bytes).unwrap();
                xml_doc(text).unwrap_or_else(|e| panic!("{name} is not well-formed: {e}"));
            }
        }
        let opf = text_of(&files, "OEBPS/content.opf");

        // The cover: in the manifest as the cover image, first in the spine.
        assert!(opf.contains(
            "<item id=\"cover-image\" href=\"images/cover.jpg\" media-type=\"image/jpeg\" properties=\"cover-image\"/>"
        ));
        assert!(opf.contains("<meta name=\"cover\" content=\"cover-image\"/>"));
        assert!(
            files
                .iter()
                .any(|(n, b)| n == "OEBPS/images/cover.jpg" && b.starts_with(&[0xFF, 0xD8]))
        );
        let spine: Vec<&str> = opf
            .lines()
            .filter_map(|l| l.strip_prefix("<itemref idref=\""))
            .map(|l| l.trim_end_matches("\"/>"))
            .collect();
        assert_eq!(spine.first(), Some(&"cover"));

        // A contents page a reader can turn to, before the story.
        let contents = spine.iter().position(|&i| i == "contents").unwrap();
        let story = spine.iter().position(|&i| i == "part-01").unwrap();
        assert!(contents < story);
        let page = text_of(&files, "OEBPS/contents.xhtml");
        assert!(page.contains("<a href=\"chapter-03.xhtml\">Chapter Three: The Long Road</a>"));
        let nav = text_of(&files, "OEBPS/nav.xhtml");
        assert!(nav.contains("epub:type=\"toc\" href=\"contents.xhtml\""));
        assert!(nav.contains("epub:type=\"cover\" href=\"cover.xhtml\""));

        // What the book says about itself.
        assert!(opf.contains("<dc:identifier id=\"isbn\">urn:isbn:9781402894626</dc:identifier>"));
        assert!(opf.contains("<dc:language>en-GB</dc:language>"));
        assert!(opf.contains("<dc:publisher>Lantern &amp; Tide</dc:publisher>"));
        assert!(opf.contains("<dc:description>Ledgers move.</dc:description>"));
        assert!(opf.contains("<meta refines=\"#series\" property=\"group-position\">2</meta>"));
        assert!(text_of(&files, "OEBPS/chapter-01.xhtml").contains("xml:lang=\"en-GB\""));

        // Back matter after the story: the ebook's and the shared, not the
        // paperback's, and nothing marked compile: false.
        let last_chapter = spine
            .iter()
            .rposition(|i| i.starts_with("chapter-"))
            .unwrap();
        let backs: Vec<&str> = spine[last_chapter + 1..].to_vec();
        assert_eq!(backs.len(), 2, "{backs:?}");
        let back_text: String = backs
            .iter()
            .map(|id| text_of(&files, &format!("OEBPS/{id}.xhtml")))
            .collect();
        assert!(back_text.contains("About the Author") && back_text.contains("Also by Ada Quill"));
        assert!(!back_text.contains("Colophon") && !back_text.contains("Never ships"));
        assert!(back_text.contains("epub:type=\"backmatter\""));
        assert!(page.contains(">About the Author</a>"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_cover_from_outside_the_book_is_copied_in_and_nothing_is_overwritten() {
        let dir = std::env::temp_dir().join(format!("grimoire-cover-in-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (root, elsewhere) = (dir.join("book"), dir.join("Pictures"));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        let jpeg = |n: u8| vec![0xFF, 0xD8, 0xFF, 0xE0, n];
        let from = elsewhere.join("Front v3.JPG");
        std::fs::write(&from, jpeg(1)).unwrap();
        assert_eq!(bring_cover(&root, &from).unwrap(), "cover.jpg");
        assert_eq!(std::fs::read(root.join("cover.jpg")).unwrap(), jpeg(1));
        // The same picture again is the one that's there.
        assert_eq!(bring_cover(&root, &from).unwrap(), "cover.jpg");
        // Another one leaves the first alone.
        std::fs::write(&from, jpeg(2)).unwrap();
        assert_eq!(bring_cover(&root, &from).unwrap(), "cover-2.jpg");
        assert_eq!(std::fs::read(root.join("cover.jpg")).unwrap(), jpeg(1));
        assert_eq!(std::fs::read(root.join("cover-2.jpg")).unwrap(), jpeg(2));
        // One that's in the book already stays where it is.
        std::fs::create_dir_all(root.join("art")).unwrap();
        std::fs::write(root.join("art/front.png"), b"\x89PNG\r\n\x1a\nx").unwrap();
        assert_eq!(
            bring_cover(&root, &root.join("art").join("front.png")).unwrap(),
            "art/front.png"
        );
        // A way round through the book's folder is still outside it.
        let round = root.join("..").join("Pictures").join("Front v3.JPG");
        assert_eq!(bring_cover(&root, &round).unwrap(), "cover-2.jpg");
        // And what an e-reader can't show isn't brought in at all.
        let gif = elsewhere.join("front.gif");
        std::fs::write(&gif, b"GIF89a").unwrap();
        let why = bring_cover(&root, &gif).unwrap_err().to_string();
        assert_eq!(why, "front.gif isn't a JPEG or a PNG");
        assert!(bring_cover(&root, &elsewhere.join("gone.jpg")).is_err());
        assert!(!is_cover(&gif) && is_cover(&from) && !is_cover(&elsewhere));
    }

    #[test]
    fn a_slip_in_an_isbn_is_noticed() {
        for good in [
            "",
            "978-0-306-40615-7",
            "9780306406157",
            "0-306-40615-2",
            "0-8044-2957-X",
        ] {
            assert_eq!(isbn_trouble(good), None, "{good}");
        }
        let few = isbn_trouble("978-0-306").unwrap();
        assert!(few.ends_with("This has 7."), "{few}");
        for slip in ["978-0-306-40651-7", "0-306-40615-3", "0-8044-X957-2"] {
            let why = isbn_trouble(slip).unwrap_or_else(|| panic!("{slip} passed"));
            assert!(why.contains("don't add up"), "{why}");
        }
    }

    #[test]
    fn a_cover_that_isnt_an_image_is_left_out() {
        let d = reader_book("reader-fake-cover");
        fs::write(d.join("cover.jpg"), "just text").unwrap();
        let p = Project::load(&d).unwrap();
        assert!(find_cover(&p).is_none());
        let files = unzip_bytes(
            &epub_with(
                &book(&p, None, Scope::Whole).unwrap(),
                &Extras {
                    meta: &p.meta.ebook,
                    back: Vec::new(),
                    cover: find_cover(&p),
                },
            )
            .unwrap(),
        );
        let opf = text_of(&files, "OEBPS/content.opf");
        assert!(!opf.contains("cover-image"));
        assert!(!files.iter().any(|(n, _)| n == "OEBPS/cover.xhtml"));
        fs::remove_dir_all(&d).unwrap();
    }

    /// The paperback's DOCX and the LibreOffice document behind its PDF.
    fn paperback_files(
        p: &Project,
        trim: Option<crate::export_print::Trim>,
    ) -> (Vec<(String, Vec<u8>)>, String) {
        let mut b = book(p, None, Scope::Whole).unwrap();
        b.front = front_pages(p, Edition::Paperback);
        let mut layout = crate::export_print::Layout::from_meta(&p.meta.paperback);
        if let Some(t) = trim {
            layout.trim = t;
        }
        let print = crate::export_print::Print {
            layout,
            back: back_pages(p, Edition::Paperback),
            meta: &p.meta.ebook,
        };
        let (docx, fodt) = crate::export_print::paperback(&b, &print).unwrap();
        (unzip_bytes(&docx), fodt)
    }

    #[test]
    fn paperback_footnotes_are_numbered_page_notes_in_both_print_files() {
        // #120: Word footnotes in the print DOCX, ODF notes in the document behind the PDF.
        let d = book_dir("paperback-notes");
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md",
            "A *claim*[^a] and another[^b].\n\n%% [^hidden]: a private note %%\n\n\
             [^a]: First note, with *emphasis*.\n\n[^b]: Second note.\n\n    It has two paragraphs.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/01-Scene-One.md",
            "\"Later\"[^c] was in the whole book -- he didn't say...\n\n[^c]: Third & \"last\".\n",
        );
        let p = Project::load(&d).unwrap();
        let (files, fodt) = paperback_files(&p, None);
        let document = text_of(&files, "word/document.xml");
        let notes = text_of(&files, "word/footnotes.xml");
        for id in 1..=3 {
            assert!(
                document.contains(&format!("<w:footnoteReference w:id=\"{id}\"/>")),
                "{document}"
            );
            assert!(
                notes.contains(&format!("<w:footnote w:id=\"{id}\">")),
                "{notes}"
            );
        }
        assert!(notes.contains("First note, with "), "{notes}");
        assert!(notes.contains("It has two paragraphs."), "{notes}");
        assert!(
            notes.contains("Third &amp; \u{201c}last\u{201d}."),
            "{notes}"
        );
        // The quotes, the dash and the dots of a book, in a scene with a note too.
        for text in [document, fodt.as_str()] {
            assert!(text.contains("\u{201c}Later\u{201d}"), "{text}");
            assert!(
                text.contains(" whole book\u{2014}he didn\u{2019}t say\u{2026}"),
                "{text}"
            );
        }
        assert!(text_of(&files, "[Content_Types].xml").contains("wordprocessingml.footnotes+xml"));
        assert!(text_of(&files, "word/_rels/document.xml.rels").contains("footnotes.xml"));
        assert!(text_of(&files, "word/styles.xml").contains("FootnoteText"));
        for text in [document, notes, fodt.as_str()] {
            assert!(
                !text.contains("[^"),
                "no Markdown note syntax reaches print"
            );
            assert!(!text.contains("private note"), "private notes stay out");
            assert!(!text.contains('\u{E000}'), "no reference marker survives");
        }
        assert_eq!(
            fodt.matches("text:note-class=\"footnote\"").count(),
            3,
            "{fodt}"
        );
        assert!(
            fodt.contains("<text:note-citation>2</text:note-citation>"),
            "{fodt}"
        );
        assert!(fodt.contains("It has two paragraphs."), "{fodt}");
        assert!(fodt.contains("style:name=\"Footnote\""), "{fodt}");
        roxmltree::Document::parse(&fodt).unwrap();
        roxmltree::Document::parse(document).unwrap();
        roxmltree::Document::parse(notes).unwrap();

        // An unresolved reference stops the paperback before any file is written.
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/01-Scene-One.md",
            "Later[^missing] in the book.\n",
        );
        let p = Project::load(&d).unwrap();
        let error = export(
            &p,
            &ExportOptions {
                docx: false,
                epub: false,
                markdown: false,
                paperback: true,
                ..all_options()
            },
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("footnote"), "{error}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_paperback_is_laid_out_for_print() {
        let d = reader_book("paperback");
        let p = Project::load(&d).unwrap();
        let (files, fodt) = paperback_files(&p, None);
        for (name, bytes) in &files {
            if name.ends_with(".xml") || name.ends_with(".rels") {
                xml_doc(std::str::from_utf8(bytes).unwrap())
                    .unwrap_or_else(|e| panic!("{name} is not well-formed: {e}"));
            }
        }
        xml_doc(&fodt).expect("the FODT is well-formed");

        // Facing pages, their own heads, hyphenation.
        let settings = text_of(&files, "word/settings.xml");
        for want in [
            "<w:mirrorMargins/>",
            "<w:evenAndOddHeaders/>",
            "<w:autoHyphenation/>",
        ] {
            assert!(settings.contains(want), "{want}");
        }
        // 6 × 9, the inside margin KDP's gutter for a short book plus an eighth.
        let doc = text_of(&files, "word/document.xml");
        assert!(doc.contains("<w:pgSz w:w=\"8640\" w:h=\"12960\"/>"));
        assert!(
            doc.contains("w:left=\"720\""),
            "inside margin 0.375 + 0.125 in"
        );
        assert!(doc.contains("w:right=\"720\""), "outside margin 0.5 in");
        // Chapters open on a right-hand page with no head on their first page.
        assert!(doc.contains("<w:headerReference w:type=\"first\" r:id=\"rIdHBlank\"/>"));
        let chapter_sections = doc
            .matches("<w:headerReference w:type=\"default\" r:id=\"rIdHTitle\"/>")
            .count();
        assert_eq!(chapter_sections, 3, "one section per chapter");
        assert!(doc.contains("<w:type w:val=\"oddPage\"/>"));
        assert!(doc.contains("<w:titlePg/>"));
        assert!(doc.contains("<w:pgNumType w:fmt=\"decimal\" w:start=\"1\"/>"));
        // Justified text; the running heads name the title and the author.
        let styles = text_of(&files, "word/styles.xml");
        assert!(styles.contains("w:styleId=\"Body\"") && styles.contains("<w:jc w:val=\"both\"/>"));
        assert!(styles.contains("<w:lang w:val=\"en-GB\""));
        assert!(text_of(&files, "word/header-title.xml").contains("The Archive"));
        assert!(text_of(&files, "word/header-author.xml").contains("Ada Quill"));
        // Scene breaks are the ornament; the paperback's back matter only.
        assert!(doc.contains("⁂"));
        assert!(doc.contains("Colophon") && doc.contains("Also by Ada Quill"));
        assert!(!doc.contains("About the Author"));

        // The PDF's document: right-hand-only openers, heads left and right.
        assert!(fodt.contains("style:page-usage=\"right\""));
        assert!(fodt.contains("style:page-usage=\"mirrored\""));
        assert!(fodt.contains("<style:header-left>"));
        assert!(fodt.contains("style:master-page-name=\"Opener\""));
        assert!(fodt.contains("fo:hyphenate=\"true\""));
        assert!(fodt.contains("fo:language=\"en\" fo:country=\"GB\""));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_paperback_trim_sets_the_page() {
        let d = reader_book("paperback-trim");
        let p = Project::load(&d).unwrap();
        let (files, fodt) = paperback_files(&p, Some(crate::export_print::Trim::T5x8));
        assert!(
            text_of(&files, "word/document.xml").contains("<w:pgSz w:w=\"7200\" w:h=\"11520\"/>")
        );
        assert!(fodt.contains("fo:page-width=\"5.0000in\" fo:page-height=\"8.0000in\""));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_book_gets_back_matter_that_waits_to_be_written() {
        let d = std::env::temp_dir().join(format!("grimoire-export-back-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        crate::project::scaffold(&d).unwrap();
        for edition in ["01-Paperback", "02-Ebook"] {
            assert!(
                d.join("back-matter")
                    .join(edition)
                    .join("02-About-the-Author.md")
                    .is_file()
            );
        }
        let p = Project::load(&d).unwrap();
        // The starter pages say compile: false, so nothing ships until written.
        assert!(back_pages(&p, Edition::Ebook).is_empty());
        assert!(back_pages(&p, Edition::Paperback).is_empty());
        fs::remove_dir_all(&d).unwrap();
    }

    /// The reader editions go through the same compile as the manuscript:
    /// empty chapters left out, typography done, TKs kept, a Prologue under
    /// its own name.
    #[test]
    fn the_epub_and_the_paperback_are_compiled_like_the_manuscript() {
        let d = reader_book("reader-pipeline");
        put(
            &d,
            "manuscript/01-Act-One/00-Prologue/01-Before.md",
            "Before the \"archive\" -- before any of it... there was TK.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/03-The-Empty-Room/01-Empty.md",
            "",
        );
        let p = Project::load(&d).unwrap();
        let out = export(
            &p,
            &ExportOptions {
                docx: false,
                epub: true,
                paperback: true,
                paperback_pdf: false,
                ..ExportOptions::default()
            },
        )
        .unwrap();
        assert_eq!(out.tks.len(), 1, "the TK is found and said");
        assert!(out.empty >= 1, "the empty chapter is counted as left out");

        let epub_path = out
            .files
            .iter()
            .find(|f| f.extension().is_some_and(|e| e == "epub"))
            .unwrap();
        let files = unzip_bytes(&fs::read(epub_path).unwrap());
        let all: String = files
            .iter()
            .filter(|(n, _)| n.ends_with(".xhtml"))
            .map(|(_, b)| String::from_utf8_lossy(b).to_string())
            .collect();
        assert!(
            all.contains("\u{201c}archive\u{201d}"),
            "curly quotes in the EPUB"
        );
        assert!(
            all.contains('\u{2014}') && all.contains('\u{2026}'),
            "dash and ellipsis"
        );
        assert!(all.contains("there was TK."), "the TK is kept");
        assert!(
            all.contains("epub:type=\"prologue\""),
            "the prologue is a prologue"
        );
        assert!(!all.contains("Empty Room"), "no page for an empty chapter");

        let docx_path = out
            .files
            .iter()
            .find(|f| f.to_string_lossy().ends_with("_Paperback.docx"))
            .expect("the paperback, named like the manuscript");
        let doc = unzip(&fs::read(docx_path).unwrap())
            .into_iter()
            .find(|(n, _, _)| n == "word/document.xml")
            .unwrap()
            .2;
        assert!(
            doc.contains("\u{201c}archive\u{201d}"),
            "curly quotes in the paperback"
        );
        assert!(doc.contains("there was TK."), "the TK is kept");
        assert!(doc.contains(">Prologue<"), "the prologue's own heading");
        assert!(!doc.contains("Empty Room"), "no page for an empty chapter");
        let (fodt, pdf) = out.paperback_document.expect("left for the caller to make");
        assert!(fodt.contains("\u{201c}archive\u{201d}"));
        assert!(pdf.to_string_lossy().ends_with("_Paperback.pdf"));
        fs::remove_dir_all(&d).unwrap();
    }

    /// What a reader sees in each file an export makes: the name of the file
    /// and its text, a paragraph to a line.
    fn as_read(d: &Path) -> Vec<(String, String)> {
        let p = Project::load(d).unwrap();
        let _ = fs::remove_dir_all(d.join("exports"));
        let made = export(
            &p,
            &ExportOptions {
                paperback: true,
                paperback_pdf: false,
                ..all_options()
            },
        )
        .unwrap();
        let mut out = vec![(
            "compile".to_string(),
            markdown(&book(&p, None, Scope::Whole).unwrap()),
        )];
        // The paperback, as it goes to the program that makes its PDF.
        let (print, _) = made.paperback_document.as_ref().unwrap();
        out.push((
            "paperback".to_string(),
            xml_doc(print)
                .unwrap()
                .descendants()
                .filter(|x| matches!(x.tag_name().name(), "p" | "h"))
                .map(|x| {
                    x.descendants()
                        .filter_map(|x| match x.tag_name().name() {
                            "tab" => Some("\t"),
                            _ => x.text().filter(|_| x.is_text()),
                        })
                        .collect::<String>()
                        + "\n"
                })
                .collect(),
        ));
        for file in &made.files {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            let bytes = fs::read(file).unwrap();
            let text = if name.ends_with(".docx") {
                let doc = unzip(&bytes);
                docx_paragraphs(entry(&doc, "word/document.xml"))
                    .into_iter()
                    .map(|(_, t)| t + "\n")
                    .collect()
            } else if name.ends_with(".epub") {
                unzip(&bytes)
                    .iter()
                    .filter(|(n, _, _)| {
                        n.ends_with(".xhtml")
                            && !["nav", "title", "contents"].iter().any(|x| n.contains(x))
                    })
                    .map(|(n, _, t)| {
                        let doc = xml_doc(t).unwrap_or_else(|e| panic!("{n}: {e}"));
                        doc.descendants()
                            .filter(|x| matches!(x.tag_name().name(), "p" | "h1" | "h2" | "h3"))
                            .map(|x| {
                                x.descendants()
                                    .filter(roxmltree::Node::is_text)
                                    .filter_map(|x| x.text())
                                    .collect::<String>()
                                    + "\n"
                            })
                            .collect::<String>()
                    })
                    .collect()
            } else {
                String::from_utf8_lossy(&bytes).into_owned()
            };
            out.push((name, text));
        }
        out
    }

    /// A link to a note is there for the writer. In the book it's only the
    /// words that stand in it.
    #[test]
    fn a_link_in_a_scene_is_only_its_words_in_the_book() {
        let d = flat_book(
            "links",
            &[(
                "Chapter One",
                "[[characters/01-Finch|Vess]] waited for [[Kaelen]].\n\n\
                 *[[characters/02-Mr-Ash]]* did not. Nor did [[Kaelen#Early years]].\n\n\
                 \"[[characters/03-Gone-Away.md]],\" he said, and left [[ open.\n",
            )],
        );
        put(
            &d,
            "characters/01-Finch.md",
            "---\ntitle: \"Finch\"\n---\n\n",
        );
        put(
            &d,
            "characters/02-Mr-Ash.md",
            "---\ntitle: \"Mr. Ash\"\n---\n\n",
        );
        for (file, text) in as_read(&d) {
            for want in [
                "Vess waited for Kaelen.",
                "Mr. Ash",
                "did not. Nor did Kaelen.",
                "“Gone Away,” he said, and left [[ open.",
            ] {
                assert!(text.contains(want), "{file} has no {want:?}:\n{text}");
            }
            assert!(!text.contains("]]"), "{file}:\n{text}");
            assert!(!text.contains("characters/"), "{file}:\n{text}");
        }
        fs::remove_dir_all(&d).unwrap();
    }

    /// The stars in a word that a writer doesn't spell out are the word's own,
    /// and however they mark the end of a scene inside a file, it's a break.
    #[test]
    fn stars_in_a_word_and_scene_breaks_are_what_the_writer_meant() {
        let d = flat_book(
            "stars",
            &[(
                "Chapter One",
                "\"What the f**k,\" they said.\n\n# # #\n\n*You f**king idiot.*\n\n###\n\n\
                 It was un*real*.\n\n§\n\nThe end.\n",
            )],
        );
        for (file, text) in as_read(&d) {
            for want in ["“What the f**k,” they said.", "You f**king idiot."] {
                assert!(text.contains(want), "{file} has no {want:?}: {text}");
            }
            let unreal = if file == "compile" || file.ends_with(".md") {
                "It was un*real*."
            } else {
                "It was unreal."
            };
            assert!(text.contains(unreal), "{file}: {text}");
            for mark in ["# # #", "###", "§"] {
                assert!(!text.contains(mark), "{file} still has {mark}: {text}");
            }
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_heading_in_a_scene_stays_in_its_chapter() {
        let d = flat_book(
            "inner",
            &[
                ("Chapter One", "It was dark.\n\n# A Song in C#\n\nLa, la.\n"),
                ("Chapter Two", "## The Letter ##\n\nDear Wren.\n"),
            ],
        );
        for (file, text) in as_read(&d) {
            assert!(text.contains("A Song in C#"), "{file}: {text}");
            assert!(text.contains("The Letter"), "{file}: {text}");
            assert!(!text.contains("The Letter #"), "{file}: {text}");
        }
        let md = fs::read_to_string(d.join("exports/the-lantern.md")).unwrap();
        assert!(md.contains("\n\n### A Song in C#\n\n"), "{md}");
        assert!(md.contains("\n\n### The Letter\n\n"), "{md}");
        let draft = crate::import::read(&d.join("exports/the-lantern.md")).unwrap();
        assert_eq!(draft.chapters(), 2, "{md}");
        fs::remove_dir_all(&d).unwrap();
    }

    /// The Word and Markdown files in `d`'s exports as they come in again,
    /// when an editor sends one back.
    fn brought_in_again(d: &Path) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for file in fs::read_dir(d.join("exports")).unwrap() {
            let file = file.unwrap().path();
            if !matches!(file.extension(), Some(x) if x == "docx" || x == "md") {
                continue;
            }
            let draft = crate::import::read(&file).unwrap();
            let mut text = vec![draft.title, draft.before];
            for part in draft.shape.parts {
                text.extend(part.title);
                for chapter in part.chapters {
                    text.push(chapter.title);
                    text.extend(chapter.scenes.into_iter().flat_map(|s| [s.title, s.body]));
                }
            }
            out.push((format!("{} again", file.display()), text.join("\n")));
        }
        assert_eq!(
            out.len(),
            3,
            "the manuscript, the paperback and the Markdown"
        );
        out
    }

    /// Every word a writer wrote for the reader is in every file an export
    /// makes, once and in order, whatever stands around it; and no word that
    /// was only for them. A file that comes in again has them all, too.
    #[test]
    fn any_words_come_out_as_they_went_in() {
        const SOUNDS: [&str; 16] = [
            "ba", "de", "fi", "go", "hu", "ka", "le", "mi", "no", "pu", "ra", "se", "ti", "vo",
            "wu", "za",
        ];
        // Each word is there once: "zz" and its number.
        fn word(n: &mut usize) -> String {
            *n += 1;
            let mut w = String::from("zz");
            let mut left = *n;
            while left > 0 {
                w.push_str(SOUNDS[left % 16]);
                left /= 16;
            }
            w
        }
        fn words(text: &str) -> Vec<&str> {
            text.split(|c: char| !c.is_ascii_lowercase())
                .filter(|w| w.starts_with("zz"))
                .collect()
        }
        fn paragraph(d: &mut Dice, n: &mut usize, want: &mut Vec<String>) -> String {
            let mut out = String::new();
            for _ in 0..1 + d.below(12) {
                let mut kept = |n: &mut usize| {
                    let w = word(n);
                    want.push(w.clone());
                    w
                };
                let piece = match d.below(40) {
                    0 => format!("*{}*", kept(n)),
                    1 => format!("**{} {}**,", kept(n), kept(n)),
                    2 => format!("_{}_.", kept(n)),
                    3 => format!("\"{}\"", kept(n)),
                    4 => format!("\"*{}*,\"", kept(n)),
                    5 => format!("'{}'", kept(n)),
                    6 => format!("{}--{}", kept(n), kept(n)),
                    7 => format!("{} - {}", kept(n), kept(n)),
                    8 => format!("{}...", kept(n)),
                    9 => format!("%% {} %%", word(n)),
                    10 => format!("{}%% {}%% ", kept(n), word(n)),
                    11 => format!("[[{}]]", kept(n)),
                    12 => format!("[[{}|{}]]", word(n), kept(n)),
                    13 => format!("[[{}#{}]]", kept(n), word(n)),
                    14 => format!("[[{}\n{}", kept(n), kept(n)),
                    15 => format!("*{}", kept(n)),
                    16 => format!("{}*", kept(n)),
                    17 => format!("**{}*", kept(n)),
                    18 => format!("<{}> & {}", kept(n), kept(n)),
                    19 => format!("]]>{}<!--{}-->", kept(n), kept(n)),
                    20 => format!("\\*{}\\* \\{}", kept(n), kept(n)),
                    21 => format!("{}\u{a0}{}\t{}", kept(n), kept(n), kept(n)),
                    22 => format!("é{}ß 他{}", kept(n), kept(n)),
                    23 => format!("\u{0}{}\u{b}{}\u{1b}", kept(n), kept(n)),
                    24 => format!("`{}`", kept(n)),
                    25 => format!("[{}](http://x.org/a_b_c)", kept(n)),
                    26 => format!("***{}***", kept(n)),
                    27 => format!("*{} **{}** {}*", kept(n), kept(n), kept(n)),
                    28 => format!("“*{}*” ‘{}’", kept(n), kept(n)),
                    29 => format!("{} TK {}", kept(n), kept(n)),
                    30 => format!("~~{}~~ =={}==", kept(n), kept(n)),
                    31 => format!("&amp;{};", kept(n)),
                    _ => kept(n),
                };
                out.push_str(&piece);
                out.push_str(d.pick(&[" ", " ", " ", "  ", "\u{2009}"]));
            }
            out
        }
        many(300, |seed, d| {
            let root = flat_book(&format!("any-{seed}"), &[]);
            let (mut n, mut want) = (0, Vec::new());
            for part in 1..=1 + d.below(3) {
                for chapter in 1..=1 + d.below(3) {
                    let folder = match (part, d.below(6)) {
                        (1, 0) => format!("manuscript/{chapter:02}-Prologue"),
                        (1, _) => format!("manuscript/{chapter:02}-Chapter"),
                        (_, _) => format!("manuscript/{:02}-Act/{chapter:02}-Chapter", part + 3),
                    };
                    for scene in 1..=d.below(4) {
                        let out_of_book = d.often(10);
                        let mut own = Vec::new();
                        let mut text = String::new();
                        if out_of_book || d.often(2) {
                            text.push_str("---\ntitle: \"A scene\"\n");
                            if out_of_book {
                                text.push_str("compile: false\n");
                            }
                            text.push_str("---\n");
                        }
                        for _ in 0..d.below(7) {
                            text.push_str(d.pick(&["\n", "\n", "\r\n", "", " \n"]));
                            match d.below(12) {
                                0 => text.push_str(d.pick(&["#", "***", "# # #", "~", "---", "§"])),
                                1 => {
                                    text.push_str(d.pick(&["> ", "# ", "### ", "#", "- ", "1. "]));
                                    text.push_str(&paragraph(d, &mut n, &mut own));
                                }
                                2 => {
                                    let note = word(&mut n);
                                    text.push_str(&format!("%% {note}\n{note} %%"));
                                }
                                _ => text.push_str(&paragraph(d, &mut n, &mut own)),
                            }
                            text.push('\n');
                        }
                        put(&root, &format!("{folder}/{scene:02}-Scene.md"), &text);
                        if !out_of_book {
                            want.extend(own);
                        }
                    }
                }
            }
            if !want.is_empty() {
                let files = as_read(&root);
                for (file, text) in files.into_iter().chain(brought_in_again(&root)) {
                    let got = words(&text);
                    let at = (0..got.len().max(want.len()))
                        .find(|&i| got.get(i).copied() != want.get(i).map(String::as_str));
                    assert!(
                        at.is_none(),
                        "{file} in {}: word {at:?} is {:?} and not {:?}",
                        root.display(),
                        at.and_then(|i| got.get(i)),
                        at.and_then(|i| want.get(i)),
                    );
                }
            }
            fs::remove_dir_all(&root).unwrap();
        });
    }

    /// A small flat book, no parts: each (folder, scene text) is one chapter.
    fn flat_book(tag: &str, chapters: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grimoire-export-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        put(
            &d,
            "novel.toml",
            "title = \"The Lantern\"\nauthor = \"Ada Quill\"\n",
        );
        for (i, (folder, text)) in chapters.iter().enumerate() {
            put(
                &d,
                &format!("manuscript/{:02}-{folder}/01-Scene.md", i + 1),
                text,
            );
        }
        d
    }

    #[test]
    fn every_epub_chapter_gets_its_own_file_even_unnumbered_ones() {
        let d = flat_book(
            "epub-ids",
            &[
                ("Chapter-One", "First words.\n"),
                ("Interlude", "A pause.\n"),
                ("Chapter-Two", "Second words.\n"),
                ("Coda", "The end of it.\n"),
                ("Chapter-Three", "Third words.\n"),
            ],
        );
        let p = Project::load(&d).unwrap();
        let bytes = epub(&book(&p, None, Scope::Whole).unwrap()).expect("the EPUB builds");
        let files = unzip_bytes(&bytes);
        let mut names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        let all = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all, "no two files share a name");
        let text: String = files
            .iter()
            .map(|(_, b)| String::from_utf8_lossy(b).to_string())
            .collect();
        for words in [
            "First words.",
            "A pause.",
            "Second words.",
            "The end of it.",
            "Third words.",
        ] {
            assert!(text.contains(words), "{words} is in the book");
        }
        fs::remove_dir_all(&d).unwrap();
    }

    /// An act that opens with one loose scene and then holds its chapters:
    /// every word of it reaches every format, in order.
    #[test]
    fn a_part_with_a_loose_scene_keeps_its_chapters() {
        let d = std::env::temp_dir().join(format!(
            "grimoire-export-loose-and-chapters-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        put(
            &d,
            "novel.toml",
            "title = \"The Lantern\"\nauthor = \"Ada Quill\"\npart_label = \"Act\"\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/00-Overture.md",
            "Loose opening words.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/01-Chapter-One/01-Scene.md",
            "First chapter words.\n",
        );
        put(
            &d,
            "manuscript/01-Act-One/02-Chapter-Two/01-Scene.md",
            "Second chapter words.\n",
        );
        let p = Project::load(&d).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();
        assert_eq!(b.words, 9, "every word is counted");
        assert_eq!(b.chapters, 2);
        assert_eq!(b.scenes, 3);
        let md = markdown(&b);
        let at = |s: &str| md.find(s).unwrap_or_else(|| panic!("{s} is missing"));
        assert!(at("ACT ONE") < at("Loose opening"));
        assert!(at("Loose opening") < at("## Chapter One"));
        assert!(at("First chapter") < at("## Chapter Two"));
        assert!(at("Second chapter") > at("## Chapter Two"));

        let (paras, ..) = docx_of(&d, &all_options());
        let text: Vec<&str> = paras.iter().map(|(_, t)| t.as_str()).collect();
        for words in [
            "Loose opening words.",
            "First chapter words.",
            "Second chapter words.",
        ] {
            assert!(text.contains(&words), "{words} is in the DOCX");
        }
        let files = unzip_bytes(&epub(&b).unwrap());
        let all: String = files
            .iter()
            .map(|(_, b)| String::from_utf8_lossy(b).to_string())
            .collect();
        for words in [
            "Loose opening words.",
            "First chapter words.",
            "Second chapter words.",
        ] {
            assert!(all.contains(words), "{words} is in the EPUB");
        }
        fs::remove_dir_all(&d).unwrap();
    }

    /// A book of loose scenes, no chapters: one scene file each.
    fn loose_book(tag: &str, scenes: &[&str]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("grimoire-export-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        put(
            &d,
            "novel.toml",
            "title = \"The Lantern\"\nauthor = \"Ada Quill\"\n",
        );
        for (i, text) in scenes.iter().enumerate() {
            put(&d, &format!("manuscript/{:02}-Scene.md", i + 1), text);
        }
        d
    }

    #[test]
    fn an_ebook_of_loose_scenes_still_has_something_in_its_contents() {
        let d = loose_book("loose-contents", &["The first scene.\n", "The second.\n"]);
        let p = Project::load(&d).unwrap();
        let files = unzip_bytes(&epub(&book(&p, None, Scope::Whole).unwrap()).unwrap());
        let contents = text_of(&files, "OEBPS/contents.xhtml");
        assert!(
            contents.contains("<a href=\"text-01.xhtml\">The Lantern</a>"),
            "the story is listed: {contents}"
        );
        let nav = text_of(&files, "OEBPS/nav.xhtml");
        assert!(nav.contains("href=\"text-01.xhtml\""), "{nav}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn loose_scenes_side_by_side_have_a_scene_break_between() {
        let d = loose_book(
            "loose-breaks",
            &["The first scene.\n", "The second scene.\n"],
        );
        let p = Project::load(&d).unwrap();
        let md = markdown(&book(&p, None, Scope::Whole).unwrap());
        assert!(
            md.contains("The first scene.\n\n\\#\n\nThe second scene."),
            "a break in the Markdown: {md}"
        );
        let (paras, ..) = docx_of(&d, &all_options());
        let one = paras
            .iter()
            .position(|(_, t)| t == "The first scene.")
            .unwrap();
        let two = paras
            .iter()
            .position(|(_, t)| t == "The second scene.")
            .unwrap();
        assert_eq!(
            paras[one + 1..two]
                .iter()
                .filter(|(s, _)| s == "SceneBreak")
                .count(),
            1,
            "a break in the DOCX"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_compiled_markdown_keeps_each_line_its_own_paragraph() {
        let d = flat_book(
            "md-paragraphs",
            &[(
                "Chapter-One",
                "First line.\nSecond line.\n\n\nThird line.\n",
            )],
        );
        let p = Project::load(&d).unwrap();
        let md = markdown(&book(&p, None, Scope::Whole).unwrap());
        assert!(
            md.contains("First line.\n\nSecond line.\n\nThird line.\n"),
            "one blank line between paragraphs, never two: {md}"
        );
        fs::remove_dir_all(&d).unwrap();
    }

    /// Where the text starts and stops on each master page of the paperback,
    /// from the page layouts LibreOffice reads: the page margin, plus the
    /// header or footer and its gap when the page has one.
    #[test]
    fn every_paperback_page_has_the_same_text_margins() {
        let d = reader_book("paperback-margins");
        let p = Project::load(&d).unwrap();
        let (_, fodt) = paperback_files(&p, None);
        let doc = xml_doc(&fodt).expect("the FODT is well-formed");
        const STYLE: &str = "urn:oasis:names:tc:opendocument:xmlns:style:1.0";
        const FO: &str = "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0";
        let inches = |v: &str| -> f64 { v.trim_end_matches("in").parse().unwrap() };
        let band = |layout: roxmltree::Node, tag: &str, gap: &str| -> f64 {
            layout
                .children()
                .find(|n| n.has_tag_name((STYLE, tag)))
                .and_then(|n| n.first_element_child())
                .map_or(0.0, |props| {
                    inches(props.attribute((FO, "min-height")).unwrap())
                        + inches(props.attribute((FO, gap)).unwrap())
                })
        };
        let mut seen = Vec::new();
        for master in doc
            .descendants()
            .filter(|n| n.has_tag_name((STYLE, "master-page")))
        {
            let name = master.attribute((STYLE, "name")).unwrap();
            let layout_name = master.attribute((STYLE, "page-layout-name")).unwrap();
            let layout = doc
                .descendants()
                .find(|n| {
                    n.has_tag_name((STYLE, "page-layout"))
                        && n.attribute((STYLE, "name")) == Some(layout_name)
                })
                .unwrap();
            let props = layout
                .children()
                .find(|n| n.has_tag_name((STYLE, "page-layout-properties")))
                .unwrap();
            let has = |tag: &str| master.children().any(|n| n.has_tag_name((STYLE, tag)));
            let top = inches(props.attribute((FO, "margin-top")).unwrap())
                + if has("header") {
                    band(layout, "header-style", "margin-bottom")
                } else {
                    0.0
                };
            let bottom = inches(props.attribute((FO, "margin-bottom")).unwrap())
                + if has("footer") {
                    band(layout, "footer-style", "margin-top")
                } else {
                    0.0
                };
            seen.push((
                name.to_string(),
                (top * 100.0).round(),
                (bottom * 100.0).round(),
            ));
        }
        assert_eq!(seen.len(), 5, "{seen:?}");
        let body = seen.iter().find(|(n, ..)| n == "Body").unwrap().clone();
        for page in &seen {
            assert_eq!(
                (page.1, page.2),
                (body.1, body.2),
                "{} has the body's margins: {seen:?}",
                page.0
            );
        }
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn titles_get_the_same_typography_as_the_prose() {
        let d = std::env::temp_dir().join(format!(
            "grimoire-export-title-typography-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&d);
        put(
            &d,
            "novel.toml",
            "title = \"Don't Look -- Yet\"\nauthor = \"Ada Quill\"\n",
        );
        put(
            &d,
            "manuscript/01-Ada's-Road/01-Chapter-One--The-'Lantern'/01-Scene.md",
            "\"Go,\" she said.\n",
        );
        let p = Project::load(&d).unwrap();
        let b = book(&p, None, Scope::Whole).unwrap();
        let md = markdown(&b);
        for t in [
            "# Don’t Look—Yet",
            "ADA’S ROAD",
            "## Chapter One\n\n*The ‘Lantern’*",
            "“Go,”",
        ] {
            assert!(md.contains(t), "{t} in the Markdown: {md}");
        }
        let (paras, ..) = docx_of(&d, &all_options());
        let all: String = paras.iter().map(|(_, t)| t.as_str()).collect();
        assert!(all.contains("‘Lantern’"), "{paras:?}");
        assert!(!all.contains('\''), "no straight quote left: {paras:?}");
        fs::remove_dir_all(&d).unwrap();
    }
}
