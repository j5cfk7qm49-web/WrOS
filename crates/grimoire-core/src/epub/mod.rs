//! Safe, bounded EPUB 2 and EPUB 3 package reader.
//!
//! Treats every input byte as hostile: enforces ZIP stream, central directory,
//! entry count, path length, compression, encryption, XML depth/event/attribute,
//! spine, and DRM limits before building any in-memory structures.

use std::io::{Read, Seek};

mod archive;
pub mod chapter;
pub mod layout;
pub mod limits;
pub mod locator;
pub mod package;
pub mod reading;
mod xhtml_entities;
mod xml;

#[cfg(test)]
mod hostile_tests;

pub use chapter::{
    Block, BlockKind, CHAPTER_STREAM_VERSION, ChapterStream, FigureBlock, FixedLayoutKind,
    LinkTarget, NodeAnchor, NoteTarget, Run, RunStyle, TableBlock, TableField, TableRow, VerseLine,
    parse_xhtml_chapter,
};
pub use layout::{
    CellMapping, ChapterLayout, DEFAULT_FIGURE_BOX_HEIGHT, DisplayLine, DisplayLineKind,
    DisplaySpan, FigureBox, LayoutOptions, LogicalPosition, MAX_READING_MEASURE, SpanStyle,
    grapheme_cell_width, reading_measure,
};
pub use limits::{EpubError, LimitKind};
pub use locator::{SuggestedLocator, suggest_locator};
pub use package::{
    Creator, EpubVersion, ManifestItem, Metadata, NavPoint, Package, PageTarget, SpineItem,
    open_package,
};
pub use xml::sanitize_label as display_label;

/// Preflighted EPUB reader that keeps one [`archive::SafeArchive`] open so
/// spine items share the same archive validation and 64 MiB scan budget.
pub struct EpubReader<R: Read + Seek> {
    archive: archive::SafeArchive<R>,
    package: Package,
    pending_scan: SpineRead,
}

#[derive(Default)]
struct SpineRead(Option<(usize, archive::EntryRead)>);

impl<R: Read + Seek> EpubReader<R> {
    /// Open and preflight an EPUB stream, parsing its package, DRM rules, and navigation.
    pub fn open(reader: R) -> Result<Self, EpubError> {
        let (archive, package) = package::open_package_with_archive(reader)?;
        Ok(Self {
            archive,
            package,
            pending_scan: SpineRead::default(),
        })
    }

    /// Borrow the parsed package metadata, manifest, spine, and navigation.
    pub fn package(&self) -> &Package {
        &self.package
    }

    /// Find a spine item the reader can show. Fixed pages have their own
    /// notice even when there is no text or picture to display.
    pub fn probe_readable_spine(
        &mut self,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<(), EpubError> {
        let visible_text = |runs: &[Run]| runs.iter().any(|run| !run.text.trim().is_empty());
        let mut last = EpubError::Damaged("EPUB has no readable spine".into());
        for index in 0..self.package.spine.len() {
            check()?;
            match self.read_spine_item_checked(index, check) {
                Ok(chapter)
                    if chapter.layout != FixedLayoutKind::Reflowable
                        || chapter.blocks.iter().any(|block| match &block.kind {
                            BlockKind::Heading { runs, .. }
                            | BlockKind::Paragraph { runs }
                            | BlockKind::ListItem { runs, .. }
                            | BlockKind::BlockQuote { runs, .. } => visible_text(runs),
                            BlockKind::Preformatted { lines } => {
                                lines.iter().any(|line| visible_text(&line.runs))
                            }
                            BlockKind::Table(table) => {
                                table.caption.is_some()
                                    || table.rows.iter().flat_map(|row| &row.fields).any(|field| {
                                        !field.value.is_empty() || field.header.is_some()
                                    })
                            }
                            BlockKind::Figure(_) => true,
                        }) =>
                {
                    return check();
                }
                Ok(_) => {}
                Err(
                    error @ (EpubError::Cancelled
                    | EpubError::LimitExceeded(LimitKind::BookScanBytes)),
                ) => {
                    return Err(error);
                }
                Err(error) => last = error,
            }
        }
        Err(last)
    }

    /// Cumulative inflated bytes decoded from this archive so far.
    pub fn decoded_bytes(&self) -> u64 {
        self.archive.decoded_bytes()
    }

    /// Reset the byte budget without discarding a paused scan's checkpoint.
    pub fn reset_scan(&mut self) {
        self.resume_scan(0);
    }

    /// Start a new scan without reusing a previous scan's verified bytes.
    pub fn start_scan(&mut self) {
        self.reset_scan();
        self.clear_spine_checkpoint();
    }

    /// Restore the bytes charged to a scan after an independent foreground read.
    pub fn resume_scan(&mut self, decoded: u64) {
        self.archive.resume_scan(decoded);
    }

    /// Read a manifest-declared local bitmap from the verified archive.
    pub fn read_image_checked(
        &mut self,
        path: &str,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<(Vec<u8>, &str), EpubError> {
        let item = self.package.manifest.iter().find(|item| item.path == path);
        let media_type = item
            .map(|item| item.media_type.as_str())
            .filter(|kind| bitmap_media_type(kind));
        let media_type =
            media_type.ok_or_else(|| EpubError::Damaged("unsupported picture".into()))?;
        let bytes = self.archive.read_checked(
            path,
            limits::MAX_IMAGE_BYTES,
            LimitKind::ImageBytes,
            check,
        )?;
        Ok((bytes, media_type))
    }

    /// Read and parse `package.spine[spine_index]` into a versioned [`ChapterStream`].
    pub fn read_spine_item(&mut self, spine_index: usize) -> Result<ChapterStream, EpubError> {
        self.read_spine_item_checked(spine_index, &|| Ok(()))
    }

    /// Check cancellation and deadlines at inflate-buffer and XHTML event boundaries.
    pub fn read_spine_item_checked(
        &mut self,
        spine_index: usize,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<ChapterStream, EpubError> {
        self.read_spine_item_with(spine_index, &mut SpineRead::default(), check)
    }

    /// Finish inflating the current scan item, or parse its already verified
    /// bytes again after a foreground request. Bytes are charged only when inflated.
    pub fn resume_spine_item(
        &mut self,
        spine_index: usize,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<ChapterStream, EpubError> {
        let mut pending = std::mem::take(&mut self.pending_scan);
        let result = self.read_spine_item_with(spine_index, &mut pending, check);
        if result.is_ok() || result.as_ref().err() == Some(&EpubError::Cancelled) {
            self.pending_scan = pending;
        }
        result
    }

    /// Whether an in-progress checkpoint is held for `spine_index`.
    pub fn has_spine_checkpoint(&self, spine_index: usize) -> bool {
        self.pending_scan
            .0
            .as_ref()
            .is_some_and(|(index, _)| *index == spine_index)
    }

    /// Release the checkpoint after processing a section or abandoning a scan.
    pub fn clear_spine_checkpoint(&mut self) {
        self.pending_scan = SpineRead::default();
    }

    fn read_spine_item_with(
        &mut self,
        spine_index: usize,
        pending: &mut SpineRead,
        check: &dyn Fn() -> Result<(), EpubError>,
    ) -> Result<ChapterStream, EpubError> {
        let spine_item = self.package.spine.get(spine_index).ok_or_else(|| {
            EpubError::Damaged(format!("spine index {spine_index} out of bounds"))
        })?;
        let manifest_item = self
            .package
            .manifest
            .iter()
            .find(|item| item.id == spine_item.idref)
            .ok_or_else(|| {
                EpubError::Damaged(format!(
                    "spine idref `{}` missing from manifest",
                    spine_item.idref
                ))
            })?;
        if !matches!(
            manifest_item.media_type.as_str(),
            "application/xhtml+xml" | "image/svg+xml"
        ) {
            return Err(EpubError::Damaged("unsupported EPUB chapter format".into()));
        }
        let path = &manifest_item.path;
        let fixed_layout = self.package.is_fixed_layout(spine_index);
        let max = limits::MAX_XHTML_ITEM_BYTES;
        let limit = LimitKind::XhtmlItemBytes;
        let read = match pending.0.take() {
            Some((index, read)) if index == spine_index => read,
            _ => self.archive.start_entry(path, max, limit)?,
        };
        let (_, read) = pending.0.insert((spine_index, read));
        let bytes = self.archive.continue_entry(path, read, max, limit, check)?;
        let xhtml = xml::decode_xml_bytes(bytes)?;
        let mut chapter = chapter::parse_in_archive(
            path,
            &xhtml,
            fixed_layout,
            &|path| self.archive.contains(path),
            check,
        )?;
        if let FixedLayoutKind::SinglePicturePage { image_path, .. } = &chapter.layout
            && !self
                .package
                .manifest
                .iter()
                .any(|item| item.path == *image_path && bitmap_media_type(&item.media_type))
        {
            chapter.layout = FixedLayoutKind::FixedText;
        }
        chapter.package_steps = self.package.spine_steps.get(spine_index).copied();
        Ok(chapter)
    }
}

fn bitmap_media_type(kind: &str) -> bool {
    matches!(
        kind,
        "image/jpeg" | "image/png" | "image/gif" | "image/webp"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    /// Build an in-memory ZIP from `(name, bytes, compression)` entries.
    fn build_zip(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            for &(name, data, method) in entries {
                let opts = SimpleFileOptions::default().compression_method(method);
                zw.start_file(name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    const CONTAINER_XML: &[u8] = br##"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"##;

    const MINIMAL_OPF_V3: &[u8] = br##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:isbn:9780000000001</dc:identifier>
    <dc:title>Along the Estuary</dc:title>
    <dc:creator id="c1">Mira Rao</dc:creator>
    <meta refines="#c1" property="role">aut</meta>
    <meta refines="#c1" property="file-as">Rao, Mira</meta>
    <dc:creator id="c2">Lin Chen</dc:creator>
    <meta refines="#c2" property="role">edt</meta>
    <meta refines="#c2" property="file-as">Chen, Lin</meta>
    <dc:language>en</dc:language>
    <dc:date>2019</dc:date>
    <dc:publisher>Estuary Press</dc:publisher>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="font1" href="fonts/serif.woff2" media-type="font/woff2"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
  </spine>
</package>"##;

    const MINIMAL_NAV_V3: &[u8] = br##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li><a href="text/ch1.xhtml#start">1. Mud and tide</a></li>
    </ol>
  </nav>
  <nav epub:type="page-list">
    <ol>
      <li><a href="text/ch1.xhtml#p42">42</a></li>
      <li><a href="text/ch1.xhtml#p43">43</a></li>
    </ol>
  </nav>
</body>
</html>"##;

    fn valid_epub3() -> Vec<u8> {
        build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                MINIMAL_OPF_V3,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/nav.xhtml",
                MINIMAL_NAV_V3,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/text/ch1.xhtml",
                b"<html/>",
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/fonts/serif.woff2",
                b"wOF2",
                CompressionMethod::Stored,
            ),
        ])
    }

    fn review_book(
        container: &[u8],
        opf: &[u8],
        chapter: &[u8],
        method: CompressionMethod,
        extra: &[(&str, &[u8], CompressionMethod)],
    ) -> Vec<u8> {
        let mut entries = vec![
            (
                "mimetype",
                b"application/epub+zip".as_slice(),
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                container,
                CompressionMethod::Stored,
            ),
            ("OEBPS/content.opf", opf, CompressionMethod::Stored),
            ("OEBPS/text/ch1.xhtml", chapter, method),
        ];
        entries.extend_from_slice(extra);
        build_zip(&entries)
    }

    #[test]
    fn empty_table_page_breaks_and_both_sides_of_a_preformatted_picture_survive() {
        let chapter = parse_xhtml_chapter(
            "ch.xhtml",
            concat!(
                "<html><body><table><tr><td><span id=\"p42\"/>Tide</td></tr></table>",
                "<pre>Before<img src=\"a.png\"/>After</pre></body></html>"
            ),
            false,
            &["a.png".into()].into(),
        )
        .unwrap();
        assert!(chapter.ids.contains_key("p42"));
        let [_, before, figure, after] = chapter.blocks.as_slice() else {
            panic!("expected table, preformatted text, picture and preformatted text");
        };
        assert!(matches!(&figure.kind, BlockKind::Figure(_)));
        for (block, want) in [(before, "Before"), (after, "After")] {
            assert!(
                matches!(&block.kind, BlockKind::Preformatted { lines } if lines[0].runs[0].text == want)
            );
        }
    }

    #[test]
    fn container_uses_unqualified_rootfile_attributes_and_rejects_fragments() {
        let container = r#"<container xmlns:ex="urn:example"><rootfiles>
            <rootfile ex:media-type="wrong" ex:full-path="missing.opf"
                media-type="application/oebps-package+xml" full-path="OEBPS/content.opf"/>
            </rootfiles></container>"#;
        let bytes = |container: &str| {
            review_book(
                container.as_bytes(),
                MINIMAL_OPF_V3,
                b"<html/>",
                CompressionMethod::Stored,
                &[],
            )
        };
        assert!(EpubReader::open(Cursor::new(bytes(container))).is_ok());
        let fragment = container.replace("content.opf", "content.opf#part");
        assert!(
            matches!(EpubReader::open(Cursor::new(bytes(&fragment))), Err(EpubError::Damaged(message)) if message.contains("has a fragment"))
        );
    }

    #[test]
    fn navigation_cdata_keeps_literal_contents_and_page_labels() {
        let nav = std::str::from_utf8(MINIMAL_NAV_V3)
            .unwrap()
            .replace("1. Mud and tide", "<![CDATA[Low & Tide]]>")
            .replace(">42</a>", "><![CDATA[42]]></a>");
        let bytes = review_book(
            CONTAINER_XML,
            MINIMAL_OPF_V3,
            b"<html/>",
            CompressionMethod::Stored,
            &[("OEBPS/nav.xhtml", nav.as_bytes(), CompressionMethod::Stored)],
        );
        let book = EpubReader::open(Cursor::new(bytes)).unwrap();
        assert_eq!(book.package().toc[0].label, "Low & Tide");
        assert_eq!(book.package().page_list[0].label, "42");
    }

    #[test]
    fn import_probe_skips_blank_reflowable_chapters_and_keeps_blank_fixed_pages() {
        let blank = b"<html><body><pre>  \n  </pre></body></html>";
        let opf = std::str::from_utf8(MINIMAL_OPF_V3).unwrap();
        let probe = |opf: &str, chapter: &[u8], extra: &[(&str, &[u8], CompressionMethod)]| {
            let bytes = review_book(
                CONTAINER_XML,
                opf.as_bytes(),
                chapter,
                CompressionMethod::Stored,
                extra,
            );
            EpubReader::open(Cursor::new(bytes))
                .unwrap()
                .probe_readable_spine(&|| Ok(()))
        };
        for chapter in [
            b"<html><body/></html>".as_slice(),
            blank,
            b"<html><body><p><br/></p></body></html>",
        ] {
            assert!(probe(opf, chapter, &[]).is_err());
        }
        let fixed = opf.replace(
            "    <dc:language>",
            "    <meta property=\"rendition:layout\">pre-paginated</meta>\n    <dc:language>",
        );
        assert!(probe(&fixed, blank, &[]).is_ok());
        let two = opf.replace("</manifest>", r#"<item id="ch2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/></manifest>"#)
            .replace("</spine>", r#"<itemref idref="ch2"/></spine>"#);
        assert!(
            probe(
                &two,
                blank,
                &[(
                    "OEBPS/text/ch2.xhtml",
                    b"<html><body><p>Tide</p></body></html>",
                    CompressionMethod::Stored
                )]
            )
            .is_ok()
        );
    }

    #[test]
    fn import_probe_stops_on_cancellation_inside_a_readable_chapter() {
        let bytes = review_book(
            CONTAINER_XML,
            MINIMAL_OPF_V3,
            b"<html><body><p>Tide</p></body></html>",
            CompressionMethod::Stored,
            &[],
        );
        let mut book = EpubReader::open(Cursor::new(bytes)).unwrap();
        let checks = std::cell::Cell::new(0);
        let result = book.probe_readable_spine(&|| {
            checks.set(checks.get() + 1);
            if checks.get() == 3 {
                Err(EpubError::Cancelled)
            } else {
                Ok(())
            }
        });
        assert_eq!(result, Err(EpubError::Cancelled));
        assert_eq!(checks.get(), 3);
    }

    #[test]
    fn fresh_scan_reinflates_a_checkpointed_item() {
        let bytes = review_book(
            CONTAINER_XML,
            MINIMAL_OPF_V3,
            b"<html><body><p>Tide</p></body></html>",
            CompressionMethod::Deflated,
            &[],
        );
        let mut book = EpubReader::open(Cursor::new(bytes)).unwrap();
        book.start_scan();
        book.resume_spine_item(0, &|| Ok(())).unwrap();
        let decoded = book.decoded_bytes();
        assert!(decoded > 0);
        book.reset_scan();
        book.resume_spine_item(0, &|| Ok(())).unwrap();
        assert_eq!(book.decoded_bytes(), 0);
        book.start_scan();
        book.resume_spine_item(0, &|| Ok(())).unwrap();
        assert_eq!(book.decoded_bytes(), decoded);
    }

    #[test]
    fn interrupted_scan_counts_each_chunk_once_and_can_lend_the_archive() {
        use std::cell::Cell;
        let xhtml = format!(
            "<html><body><p>{}</p></body></html>",
            "tides ".repeat(6_000)
        );
        for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            let bytes = review_book(CONTAINER_XML, MINIMAL_OPF_V3, xhtml.as_bytes(), method, &[]);
            let mut reader = EpubReader::open(Cursor::new(bytes)).unwrap();
            reader.reset_scan();
            for _ in 0..3 {
                let checks = Cell::new(0);
                assert!(matches!(
                    reader.resume_spine_item(0, &|| {
                        checks.set(checks.get() + 1);
                        if checks.get() == 3 {
                            Err(EpubError::Cancelled)
                        } else {
                            Ok(())
                        }
                    }),
                    Err(EpubError::Cancelled)
                ));
                let scanned = reader.decoded_bytes();
                assert!(scanned > 0 && scanned < xhtml.len() as u64);
                reader.reset_scan();
                reader.read_spine_item(0).unwrap(); // Foreground work seeks elsewhere.
                reader.resume_scan(scanned);
            }
            reader.resume_spine_item(0, &|| Ok(())).unwrap();
            assert_eq!(reader.decoded_bytes(), xhtml.len() as u64);
        }
    }

    #[test]
    fn package_url_remote_font_and_multiline_title_are_handled_locally() {
        let container = std::str::from_utf8(CONTAINER_XML)
            .unwrap()
            .replace("content.opf", "cont%65nt.opf");
        let opf = std::str::from_utf8(MINIMAL_OPF_V3)
            .unwrap()
            .replace("fonts/serif.woff2", "https://example.invalid/serif.woff2")
            .replace("Along the Estuary", "Tide\n\tNotes");
        let bytes = review_book(
            container.as_bytes(),
            opf.as_bytes(),
            b"<html/>",
            CompressionMethod::Stored,
            &[],
        );
        let package = open_package(Cursor::new(bytes)).unwrap();
        assert_eq!(package.metadata.titles, ["Tide Notes"]);
        assert!(!package.manifest.iter().any(|entry| entry.id == "font1"));
    }

    #[test]
    fn a_creator_refinement_is_used_only_once() {
        let opf = std::str::from_utf8(MINIMAL_OPF_V3).unwrap()
            .replace("<dc:creator id=\"c1\">Mira Rao</dc:creator>",
                "<dc:creator id=\"c1\">Mira Rao</dc:creator><dc:creator id=\"c1\">Extra credit</dc:creator>");
        let bytes = review_book(
            CONTAINER_XML,
            opf.as_bytes(),
            b"<html/>",
            CompressionMethod::Stored,
            &[],
        );
        let package = open_package(Cursor::new(bytes)).unwrap();
        assert_eq!(
            package.metadata.creators[0].file_as.as_deref(),
            Some("Rao, Mira")
        );
        assert_eq!(package.metadata.creators[1].file_as, None);
    }

    #[test]
    fn an_escaped_namespace_still_identifies_adept() {
        let bytes = review_book(
            CONTAINER_XML,
            MINIMAL_OPF_V3,
            b"<html/>",
            CompressionMethod::Stored,
            &[(
                "META-INF/rights.xml",
                br#"<a:rights xmlns:a="http://ns.adobe.com/ad&#101;pt"/>"#,
                CompressionMethod::Stored,
            )],
        );
        assert!(matches!(
            open_package(Cursor::new(bytes)),
            Err(EpubError::DrmProtected(_))
        ));
    }

    #[test]
    fn damaged_optional_navigation_falls_back_to_ncx() {
        let opf = std::str::from_utf8(MINIMAL_OPF_V3).unwrap().replace("</manifest>",
            "<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/></manifest>");
        let ncx =
            br#"<ncx><navMap><navPoint><navLabel><text><![CDATA[Tidal Notes]]></text></navLabel>
            <content src="text/ch1.xhtml"/></navPoint></navMap></ncx>"#;
        let nav = b"<html><body>Original EPUB navigation text</body></html>";
        let mut bytes = review_book(
            CONTAINER_XML,
            opf.as_bytes(),
            b"<html/>",
            CompressionMethod::Stored,
            &[
                ("OEBPS/nav.xhtml", nav, CompressionMethod::Stored),
                ("OEBPS/toc.ncx", ncx, CompressionMethod::Stored),
            ],
        );
        let offset = bytes
            .windows(nav.len())
            .position(|window| window == nav)
            .unwrap();
        bytes[offset + 12] = b'x';
        let package = open_package(Cursor::new(bytes)).unwrap();
        assert_eq!(package.toc[0].label, "Tidal Notes");
    }

    #[test]
    fn chapter_requires_a_content_root() {
        assert!(matches!(
            parse_xhtml_chapter(
                "c.xhtml",
                "<metadata><title>Not a chapter</title></metadata>",
                false,
                &Default::default()
            ),
            Err(EpubError::Damaged(_))
        ));
    }

    #[test]
    fn nested_table_keeps_the_outer_cells_and_inline_words() {
        let xhtml = "<html><body><table><tr><td>Before <em>low</em>tide   \
            <table><tr><td>Inner</td><td>Second</td></tr></table>after</td><td>Outer</td></tr>\
            </table><p>Following</p></body></html>";
        let chapter = parse_xhtml_chapter("c.xhtml", xhtml, false, &Default::default()).unwrap();
        let BlockKind::Table(table) = &chapter.blocks[0].kind else {
            panic!("missing table")
        };
        assert!(table.complex);
        assert_eq!(
            table.rows[0].fields[0].value,
            "Before lowtide Inner Second after"
        );
        assert_eq!(table.rows[0].fields[1].value, "Outer");
        assert!(matches!(
            chapter.blocks[1].kind,
            BlockKind::Paragraph { .. }
        ));
    }

    #[test]
    fn a_nested_div_keeps_verse_mode_and_svg_description_keeps_its_picture() {
        let xhtml = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
           <section epub:type="verse"><div><p>First</p></div><p>Second</p></section>
           <svg><desc>Sand &amp; sea</desc><image href="tide.png"/></svg>
           </body></html>"#;
        let chapter = parse_xhtml_chapter(
            "c.xhtml",
            xhtml,
            false,
            &["tide.png".to_owned()].into_iter().collect(),
        )
        .unwrap();
        let BlockKind::Preformatted { lines } = &chapter.blocks[0].kind else {
            panic!("missing verse")
        };
        assert_eq!(
            lines
                .iter()
                .flat_map(|line| line.runs.iter().map(|run| run.text.as_str()))
                .collect::<Vec<_>>(),
            ["First", "Second"]
        );
        let BlockKind::Figure(figure) = &chapter.blocks[1].kind else {
            panic!("missing figure")
        };
        assert_eq!(figure.image_path.as_deref(), Some("tide.png"));
        assert_eq!(figure.alt.as_deref(), Some("Sand & sea"));
    }

    #[test]
    fn opens_valid_epub3_with_creators_file_as_toc_and_page_list() {
        let pkg = open_package(Cursor::new(valid_epub3())).unwrap();
        assert_eq!(pkg.version, EpubVersion::V3);
        assert_eq!(pkg.opf_path, "OEBPS/content.opf");
        assert_eq!(pkg.metadata.titles, vec!["Along the Estuary"]);
        assert_eq!(pkg.metadata.languages, vec!["en"]);
        assert_eq!(pkg.metadata.date.as_deref(), Some("2019"));
        assert_eq!(pkg.metadata.publisher.as_deref(), Some("Estuary Press"));
        assert_eq!(pkg.metadata.identifiers, vec!["urn:isbn:9780000000001"]);
        assert_eq!(
            pkg.metadata.creators,
            vec![
                Creator {
                    name: "Mira Rao".into(),
                    role: Some("aut".into()),
                    file_as: Some("Rao, Mira".into()),
                },
                Creator {
                    name: "Lin Chen".into(),
                    role: Some("edt".into()),
                    file_as: Some("Chen, Lin".into()),
                },
            ]
        );
        assert_eq!(pkg.spine.len(), 1);
        assert_eq!(pkg.spine[0].idref, "ch1");
        assert_eq!(
            pkg.toc,
            vec![NavPoint {
                label: "1. Mud and tide".into(),
                path: Some("OEBPS/text/ch1.xhtml".into()),
                fragment: Some("start".into()),
                depth: 0,
            }]
        );
        assert_eq!(
            pkg.page_list,
            vec![
                PageTarget {
                    label: "42".into(),
                    path: "OEBPS/text/ch1.xhtml".into(),
                    fragment: Some("p42".into()),
                },
                PageTarget {
                    label: "43".into(),
                    path: "OEBPS/text/ch1.xhtml".into(),
                    fragment: Some("p43".into()),
                },
            ]
        );
    }

    #[test]
    fn opens_valid_epub2_with_ncx_toc_and_page_list() {
        let opf = br##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:opf="http://www.idpf.org/2007/opf">
    <dc:title>Tidal Notes</dc:title>
    <dc:creator opf:role="aut" opf:file-as="Rao, Mira">Mira Rao</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx">
    <itemref idref="c1"/>
  </spine>
</package>"##;
        let ncx = br##"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE ncx PUBLIC "-//NISO//DTD ncx 2005-1//EN" "http://www.daisy.org/z3986/2005/ncx-2005-1.dtd">
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="np1" playOrder="1">
      <navLabel><text>Chapter 1</text></navLabel>
      <content src="ch1.xhtml#c1"/>
    </navPoint>
  </navMap>
  <pageList>
    <pageTarget id="pt1" type="normal" value="12">
      <navLabel><text>12</text></navLabel>
      <content src="ch1.xhtml#p12"/>
    </pageTarget>
  </pageList>
</ncx>"##;
        let bytes = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/content.opf", opf, CompressionMethod::Deflated),
            ("OEBPS/toc.ncx", ncx, CompressionMethod::Deflated),
            (
                "OEBPS/ch1.xhtml",
                br#"<html><body><h1 id="c1">Chapter 1</h1><span id="p12"/><p id="passage">The tide turned.</p></body></html>"#,
                CompressionMethod::Deflated,
            ),
        ]);
        let mut book = EpubReader::open(Cursor::new(bytes)).unwrap();
        let chapter = book.read_spine_item(0).unwrap();
        let pkg = book.package();
        assert_eq!(pkg.version, EpubVersion::V2);
        assert_eq!(
            pkg.metadata.creators[0].file_as.as_deref(),
            Some("Rao, Mira")
        );
        assert_eq!(pkg.toc.len(), 1);
        assert_eq!(pkg.toc[0].label, "Chapter 1");
        assert_eq!(pkg.toc[0].path.as_deref(), Some("OEBPS/ch1.xhtml"));
        assert_eq!(pkg.page_list.len(), 1);
        assert_eq!(pkg.page_list[0].label, "12");
        let passage = &chapter.ids["passage"];
        assert_eq!(
            suggest_locator(pkg, &chapter, passage, passage),
            SuggestedLocator::PrintedPage("12".into())
        );
    }

    #[test]
    fn refuses_archive_over_128_mib_stream_limit() {
        /// A tiny virtual stream reporting a huge size via `SeekFrom::End(0)` without allocating.
        struct VirtualSizeStream(u64);
        impl Read for VirtualSizeStream {
            fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
                Ok(0)
            }
        }
        impl Seek for VirtualSizeStream {
            fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
                match pos {
                    SeekFrom::End(0) => Ok(self.0),
                    SeekFrom::Start(p) => Ok(p),
                    _ => Ok(0),
                }
            }
        }
        let err = open_package(VirtualSizeStream(limits::MAX_ARCHIVE_BYTES + 1)).unwrap_err();
        assert_eq!(err, EpubError::LimitExceeded(LimitKind::ArchiveBytes));
    }

    #[test]
    fn refuses_zip_entries_over_limit_and_accepts_at_limit() {
        // Test at and just over MAX_ZIP_ENTRIES by crafting EOCD total_entries.
        let mut bytes = valid_epub3();
        let eocd_pos = bytes
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
            .unwrap();
        let over = (limits::MAX_ZIP_ENTRIES + 1) as u16;
        bytes[eocd_pos + 8..eocd_pos + 10].copy_from_slice(&over.to_le_bytes());
        bytes[eocd_pos + 10..eocd_pos + 12].copy_from_slice(&over.to_le_bytes());
        assert_eq!(
            open_package(Cursor::new(bytes)).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::ZipEntries)
        );
    }

    #[test]
    fn refuses_central_directory_over_4_mib_before_zip_index_allocation() {
        let mut bytes = valid_epub3();
        let eocd_pos = bytes
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
            .unwrap();
        let over_cd: u32 = (limits::MAX_CENTRAL_DIR_BYTES as u32) + 1;
        bytes[eocd_pos + 12..eocd_pos + 16].copy_from_slice(&over_cd.to_le_bytes());
        assert_eq!(
            open_package(Cursor::new(bytes)).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::CentralDirectoryBytes)
        );
    }

    #[test]
    fn refuses_path_over_512_bytes_and_accepts_512_bytes() {
        let exact = format!("OEBPS/{}", "a".repeat(512 - "OEBPS/".len()));
        assert_eq!(exact.len(), 512);
        let ok_zip = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                MINIMAL_OPF_V3,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/text/ch1.xhtml",
                b"<html/>",
                CompressionMethod::Stored,
            ),
            (&exact, b"ok", CompressionMethod::Stored),
        ]);
        assert!(open_package(Cursor::new(ok_zip)).is_ok());

        let too_long = format!("OEBPS/{}", "a".repeat(513 - "OEBPS/".len()));
        assert_eq!(too_long.len(), 513);
        let bad_zip = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                MINIMAL_OPF_V3,
                CompressionMethod::Deflated,
            ),
            (&too_long, b"no", CompressionMethod::Stored),
        ]);
        assert_eq!(
            open_package(Cursor::new(bad_zip)).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::PathBytes)
        );
    }

    #[test]
    fn refuses_zip_bomb_and_lying_declared_size() {
        // 1. Declared size over 512 MiB total uncompressed cap.
        let mut bomb = valid_epub3();
        let eocd_pos = bomb
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
            .unwrap();
        let cd_offset =
            u32::from_le_bytes(bomb[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;
        // Patch first central directory entry's uncompressed size to 600 MiB.
        let huge: u32 = 600 * 1024 * 1024;
        bomb[cd_offset + 24..cd_offset + 28].copy_from_slice(&huge.to_le_bytes());
        assert_eq!(
            open_package(Cursor::new(bomb)).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::UncompressedArchiveBytes)
        );

        // 2. Lying declared size: OPF actually inflates to > 512 KiB (compresses tiny),
        //    even if central directory and local header claim a small uncompressed size.
        let huge_opf = format!(
            "<package version=\"3.0\"><metadata>{}</metadata><manifest/><spine/></package>",
            " ".repeat(limits::MAX_PACKAGE_FILE_BYTES + 1024)
        );
        let mut lying = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                huge_opf.as_bytes(),
                CompressionMethod::Deflated,
            ),
        ]);
        // First verify honest oversized OPF is rejected with PackageFileBytes.
        assert_eq!(
            open_package(Cursor::new(lying.clone())).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::PackageFileBytes)
        );
        // Now lie in the central directory & local header by claiming uncompressed size = 100 bytes.
        let target_name = b"OEBPS/content.opf";
        let fake_size: u32 = 100;
        let eocd_pos = lying
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
            .unwrap();
        let cd_offset =
            u32::from_le_bytes(lying[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;
        let cd_pos = lying[cd_offset..eocd_pos]
            .windows(target_name.len())
            .position(|w| w == target_name)
            .unwrap()
            + cd_offset
            - 46;
        lying[cd_pos + 24..cd_pos + 28].copy_from_slice(&fake_size.to_le_bytes());
        let local_off =
            u32::from_le_bytes(lying[cd_pos + 42..cd_pos + 46].try_into().unwrap()) as usize;
        lying[local_off + 22..local_off + 26].copy_from_slice(&fake_size.to_le_bytes());
        assert_eq!(
            open_package(Cursor::new(lying)).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::PackageFileBytes)
        );
    }

    #[test]
    fn refuses_encrypted_zip_entry_and_split_archive() {
        // Encrypted ZIP entry (GP bit 0 set in central directory).
        let mut enc = valid_epub3();
        let eocd_pos = enc
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
            .unwrap();
        let cd_offset =
            u32::from_le_bytes(enc[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;
        let flags =
            u16::from_le_bytes(enc[cd_offset + 8..cd_offset + 10].try_into().unwrap()) | 0x0001;
        enc[cd_offset + 8..cd_offset + 10].copy_from_slice(&flags.to_le_bytes());
        assert!(matches!(
            open_package(Cursor::new(enc)),
            Err(EpubError::DrmProtected(_))
        ));

        // Split archive (disk_num = 1 in EOCD).
        let mut split = valid_epub3();
        let eocd_pos = split
            .windows(4)
            .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
            .unwrap();
        split[eocd_pos + 4..eocd_pos + 6].copy_from_slice(&1u16.to_le_bytes());
        assert!(matches!(
            open_package(Cursor::new(split)),
            Err(EpubError::Damaged(_))
        ));
    }

    #[test]
    fn refuses_duplicate_normalized_traversal_absolute_and_backslash_paths() {
        // Duplicate after normalization (`OEBPS/./a.txt` vs `OEBPS/a.txt`).
        let dup = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                MINIMAL_OPF_V3,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/a.txt", b"1", CompressionMethod::Stored),
            ("OEBPS/./a.txt", b"2", CompressionMethod::Stored),
        ]);
        assert!(matches!(
            open_package(Cursor::new(dup)),
            Err(EpubError::Damaged(_))
        ));

        // Traversal `..`, absolute `/etc/passwd`, and backslash `OEBPS\evil.xhtml`.
        for bad in ["../escape.txt", "/abs/path.txt", r"OEBPS\evil.xhtml"] {
            let z = build_zip(&[
                (
                    "mimetype",
                    b"application/epub+zip",
                    CompressionMethod::Stored,
                ),
                (
                    "META-INF/container.xml",
                    CONTAINER_XML,
                    CompressionMethod::Deflated,
                ),
                (
                    "OEBPS/content.opf",
                    MINIMAL_OPF_V3,
                    CompressionMethod::Deflated,
                ),
                (bad, b"x", CompressionMethod::Stored),
            ]);
            assert!(
                matches!(open_package(Cursor::new(z)), Err(EpubError::Damaged(_))),
                "expected Damaged for `{bad}`"
            );
        }
    }

    #[test]
    fn refuses_missing_or_wrong_mimetype_and_missing_container() {
        // Missing mimetype.
        let no_mime = build_zip(&[(
            "META-INF/container.xml",
            CONTAINER_XML,
            CompressionMethod::Deflated,
        )]);
        assert!(matches!(
            open_package(Cursor::new(no_mime)),
            Err(EpubError::NotAnEpub(_))
        ));

        // Wrong mimetype content.
        let wrong_mime = build_zip(&[
            ("mimetype", b"text/plain", CompressionMethod::Stored),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
        ]);
        assert!(matches!(
            open_package(Cursor::new(wrong_mime)),
            Err(EpubError::NotAnEpub(_))
        ));

        // Missing container.xml.
        let no_container = build_zip(&[(
            "mimetype",
            b"application/epub+zip",
            CompressionMethod::Stored,
        )]);
        assert!(matches!(
            open_package(Cursor::new(no_container)),
            Err(EpubError::Damaged(_))
        ));
    }

    #[test]
    fn refuses_too_many_spine_items_deep_xml_and_too_many_xml_events() {
        // 1. Spine at 2,049 items (> MAX_SPINE_ITEMS = 2,048).
        let mut refs = String::new();
        for _ in 0..=limits::MAX_SPINE_ITEMS {
            refs.push_str("<itemref idref=\"c1\"/>");
        }
        let opf = format!(
            "<package version=\"3.0\"><metadata><dc:title xmlns:dc=\"http://purl.org/dc/elements/1.1/\">T</dc:title></metadata><manifest><item id=\"c1\" href=\"c1.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine>{refs}</spine></package>"
        );
        let z = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                opf.as_bytes(),
                CompressionMethod::Deflated,
            ),
        ]);
        assert_eq!(
            open_package(Cursor::new(z)).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::SpineItems)
        );

        // 2. Deep XML nesting (> MAX_XML_DEPTH = 64).
        let depth = limits::MAX_XML_DEPTH + 2;
        let deep_xml = format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth));
        let z_deep = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                deep_xml.as_bytes(),
                CompressionMethod::Deflated,
            ),
        ]);
        assert_eq!(
            open_package(Cursor::new(z_deep)).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::XmlDepth)
        );

        // 3. Too many XML events (> MAX_XML_EVENTS = 100,000, while still < 512 KiB).
        // `<a/>` is 4 bytes -> 100,005 empty tags is ~400 KiB (< 512 KiB) and > 100,000 events.
        let many_events = format!("<r>{}</r>", "<a/>".repeat(limits::MAX_XML_EVENTS + 5));
        assert!(many_events.len() < limits::MAX_PACKAGE_FILE_BYTES);
        let z_events = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                many_events.as_bytes(),
                CompressionMethod::Deflated,
            ),
        ]);
        assert_eq!(
            open_package(Cursor::new(z_events)).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::XmlEvents)
        );
    }

    #[test]
    fn handles_drm_and_font_obfuscation_rules() {
        let make_with_enc = |enc_xml: &[u8]| {
            build_zip(&[
                (
                    "mimetype",
                    b"application/epub+zip",
                    CompressionMethod::Stored,
                ),
                (
                    "META-INF/container.xml",
                    CONTAINER_XML,
                    CompressionMethod::Deflated,
                ),
                (
                    "META-INF/encryption.xml",
                    enc_xml,
                    CompressionMethod::Deflated,
                ),
                (
                    "OEBPS/content.opf",
                    MINIMAL_OPF_V3,
                    CompressionMethod::Deflated,
                ),
                (
                    "OEBPS/nav.xhtml",
                    MINIMAL_NAV_V3,
                    CompressionMethod::Deflated,
                ),
                (
                    "OEBPS/text/ch1.xhtml",
                    b"<html/>",
                    CompressionMethod::Deflated,
                ),
                (
                    "OEBPS/fonts/serif.woff2",
                    b"wOF2",
                    CompressionMethod::Stored,
                ),
            ])
        };

        // 1. IDPF font obfuscation on a declared font -> ACCEPTED.
        let idpf_font = br##"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
          <enc:EncryptedData>
            <enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>
            <enc:CipherData><enc:CipherReference URI="OEBPS/fonts/serif.woff2"/></enc:CipherData>
          </enc:EncryptedData>
        </encryption>"##;
        assert!(open_package(Cursor::new(make_with_enc(idpf_font))).is_ok());

        // 2. Adobe font obfuscation on a declared font -> ACCEPTED.
        let adobe_font = br##"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
          <enc:EncryptedData>
            <enc:EncryptionMethod Algorithm="http://ns.adobe.com/pdf/enc#RC"/>
            <enc:CipherData><enc:CipherReference URI="OEBPS/fonts/serif.woff2"/></enc:CipherData>
          </enc:EncryptedData>
        </encryption>"##;
        assert!(open_package(Cursor::new(make_with_enc(adobe_font))).is_ok());

        // 3. Font obfuscation on a chapter (non-font) -> REFUSED as DRM.
        let font_alg_on_chapter = br##"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
          <enc:EncryptedData>
            <enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>
            <enc:CipherData><enc:CipherReference URI="OEBPS/text/ch1.xhtml"/></enc:CipherData>
          </enc:EncryptedData>
        </encryption>"##;
        assert!(matches!(
            open_package(Cursor::new(make_with_enc(font_alg_on_chapter))),
            Err(EpubError::DrmProtected(_))
        ));

        // 4. AES / DRM encryption on a chapter -> REFUSED as DRM.
        let aes_drm = br##"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
          <enc:EncryptedData>
            <enc:EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes128-cbc"/>
            <enc:CipherData><enc:CipherReference URI="OEBPS/text/ch1.xhtml"/></enc:CipherData>
          </enc:EncryptedData>
        </encryption>"##;
        assert!(matches!(
            open_package(Cursor::new(make_with_enc(aes_drm))),
            Err(EpubError::DrmProtected(_))
        ));

        // 5. Unknown encryption algorithm on a font -> REFUSED as DRM.
        let unknown_alg = br##"<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
          <enc:EncryptedData>
            <enc:EncryptionMethod Algorithm="http://example.invalid/custom-drm"/>
            <enc:CipherData><enc:CipherReference URI="OEBPS/fonts/serif.woff2"/></enc:CipherData>
          </enc:EncryptedData>
        </encryption>"##;
        assert!(matches!(
            open_package(Cursor::new(make_with_enc(unknown_alg))),
            Err(EpubError::DrmProtected(_))
        ));
        let duplicate = String::from_utf8(idpf_font.to_vec()).unwrap().replace(
            "<enc:CipherData>",
            "<enc:EncryptionMethod Algorithm=\"unknown\"/><enc:CipherData>",
        );
        assert!(matches!(
            open_package(Cursor::new(make_with_enc(duplicate.as_bytes()))),
            Err(EpubError::DrmProtected(_))
        ));
    }

    fn custom_epub(
        container: &[u8],
        opf: &[u8],
        resources: &[(&str, &[u8], CompressionMethod)],
    ) -> Vec<u8> {
        let mut entries = vec![
            (
                "mimetype",
                b"application/epub+zip".as_slice(),
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                container,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/content.opf", opf, CompressionMethod::Deflated),
            (
                "OEBPS/text/ch1.xhtml",
                b"<html/>",
                CompressionMethod::Stored,
            ),
        ];
        entries.extend_from_slice(resources);
        build_zip(&entries)
    }

    #[test]
    fn a_rights_notice_is_permitted_and_an_adept_license_is_refused() {
        let check = |rights| {
            open_package(Cursor::new(custom_epub(
                CONTAINER_XML,
                MINIMAL_OPF_V3,
                &[("META-INF/rights.xml", rights, CompressionMethod::Stored)],
            )))
        };
        assert!(check(br#"<rights><license>CC BY 4.0</license></rights>"#).is_ok());
        assert!(matches!(
            check(br#"<a:rights xmlns:a="http://ns.adobe.com/adept"><a:licenseToken/></a:rights>"#),
            Err(EpubError::DrmProtected(_))
        ));
    }

    #[test]
    fn checks_container_through_eof_and_refuses_an_unreadable_spine() {
        let mut container = CONTAINER_XML.to_vec();
        container.extend_from_slice(b"<second/>");
        assert!(matches!(
            open_package(Cursor::new(custom_epub(&container, MINIMAL_OPF_V3, &[]))),
            Err(EpubError::Damaged(_))
        ));

        let opf = String::from_utf8(MINIMAL_OPF_V3.to_vec())
            .unwrap()
            .replace("text/ch1.xhtml", "missing.xhtml");
        assert!(matches!(
            open_package(Cursor::new(custom_epub(CONTAINER_XML, opf.as_bytes(), &[]))),
            Err(EpubError::Damaged(_))
        ));
    }

    #[test]
    fn bad_navigation_falls_back_and_percent_encoded_fragments_resolve_once() {
        let run = |nav| {
            open_package(Cursor::new(custom_epub(
                CONTAINER_XML,
                MINIMAL_OPF_V3,
                &[("OEBPS/nav.xhtml", nav, CompressionMethod::Stored)],
            )))
            .unwrap()
        };
        assert!(run(b"<html>").toc.is_empty());
        let pkg = run(
            br#"<html xmlns:epub="http://www.idpf.org/2007/ops"><nav epub:type="toc"><ol>
            <li><a href="https://example.invalid">External</a></li>
            <li><a href="text/ch1.xhtml#caf%C3%A9%2520">Chapter</a></li>
        </ol></nav></html>"#,
        );
        assert_eq!(pkg.toc.len(), 1);
        assert_eq!(pkg.toc[0].fragment.as_deref(), Some("café%20"));
    }

    #[test]
    fn local_zip_headers_and_consumed_crc_must_match() {
        let bytes = valid_epub3();
        let mut bad_name = bytes.clone();
        // The mimetype local filename begins just after its fixed 30-byte header.
        bad_name[30] = b'x';
        assert!(matches!(
            open_package(Cursor::new(bad_name)),
            Err(EpubError::Damaged(_))
        ));
        let mut encrypted = bytes.clone();
        encrypted[6] |= 1;
        assert!(matches!(
            open_package(Cursor::new(encrypted)),
            Err(EpubError::DrmProtected(_))
        ));

        // Keep the local and central sizes and CRC but alter the stored media-type bytes.
        let mut crc = bytes;
        crc[38] ^= 1;
        assert!(matches!(
            open_package(Cursor::new(crc)),
            Err(EpubError::Damaged(_))
        ));
    }

    #[test]
    fn parses_all_block_kinds_nested_lists_verse_table_figure_and_notes() {
        let xhtml = r##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head>
  <title>Ignored Head</title>
  <style>body { color: red; }</style>
  <script>alert("no");</script>
</head>
<body style="font-size: 99px">
  <h2 id="h-tide">3. Mud and <em>tide</em></h2>
  <p id="p1">We marked the <strong>waterline</strong>.<a epub:type="noteref" role="doc-noteref" href="#fn-1">[1]</a></p>
  <ol start="3">
    <li>Third item
      <ul>
        <li>Nested bullet</li>
      </ul>
    </li>
    <li value="10">Tenth item</li>
  </ol>
  <blockquote><p>Quoted line.</p></blockquote>
  <pre>  First verse line
    Indented second line</pre>
  <table>
    <caption>Tide table</caption>
    <tr><th id="col-t">Time</th><th id="col-h">Height</th></tr>
    <tr><td headers="col-t" colspan="2">Low tide</td></tr>
  </table>
  <figure id="fig-west">
    <img src="../images/bank.png" alt="Stakes beside the waterline"/>
    <figcaption>Figure 4. <em>West bank</em>.</figcaption>
  </figure>
  <aside id="fn-1" epub:type="footnote" role="doc-footnote">
    <p>Field note from low tide. <a epub:type="backlink" role="doc-backlink" href="#p1">↩</a></p>
  </aside>
</body>
</html>"##.as_bytes();

        let opf = br##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:test:blocks</dc:identifier>
    <dc:title>Blocks</dc:title>
  </metadata>
  <manifest>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="img1" href="images/bank.png" media-type="image/png"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"##;

        let bytes = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/content.opf", opf, CompressionMethod::Deflated),
            ("OEBPS/text/ch1.xhtml", xhtml, CompressionMethod::Deflated),
            (
                "OEBPS/images/bank.png",
                b"\x89PNG",
                CompressionMethod::Stored,
            ),
        ]);

        let mut reader = EpubReader::open(Cursor::new(bytes)).unwrap();
        let stream = reader.read_spine_item(0).unwrap();
        assert_eq!(stream.version, CHAPTER_STREAM_VERSION);
        assert_eq!(stream.layout, FixedLayoutKind::Reflowable);
        assert!(stream.ids.contains_key("h-tide"));
        assert!(stream.ids.contains_key("fn-1"));

        // Heading
        match &stream.blocks[0].kind {
            BlockKind::Heading { level, runs } => {
                assert_eq!(*level, 2);
                assert_eq!(runs[0].text, "3. Mud and ");
                assert_eq!(runs[1].text, "tide");
                assert!(runs[1].style.emphasis);
            }
            other => panic!("expected Heading, got {other:?}"),
        }

        // Paragraph with strong + noteref
        match &stream.blocks[1].kind {
            BlockKind::Paragraph { runs } => {
                assert!(runs.iter().any(|r| r.text == "waterline" && r.style.strong));
                let nr = runs.iter().find(|r| r.is_note_ref).unwrap();
                assert_eq!(
                    nr.link,
                    Some(LinkTarget {
                        path: "OEBPS/text/ch1.xhtml".into(),
                        fragment: Some("fn-1".into()),
                    })
                );
            }
            other => panic!("expected Paragraph, got {other:?}"),
        }

        // Nested ordered/unordered list items with numbers
        assert!(matches!(
            &stream.blocks[2].kind,
            BlockKind::ListItem {
                ordered: true,
                number: Some(3),
                depth: 0,
                ..
            }
        ));
        assert!(matches!(
            &stream.blocks[3].kind,
            BlockKind::ListItem {
                ordered: false,
                number: None,
                depth: 1,
                ..
            }
        ));
        assert!(matches!(
            &stream.blocks[4].kind,
            BlockKind::ListItem {
                ordered: true,
                number: Some(10),
                depth: 0,
                ..
            }
        ));

        // BlockQuote
        assert!(matches!(
            &stream.blocks[5].kind,
            BlockKind::BlockQuote { depth: 1, .. }
        ));

        // Preformatted / verse with indents
        match &stream.blocks[6].kind {
            BlockKind::Preformatted { lines } => {
                assert_eq!(lines.len(), 2);
                assert_eq!(lines[0].indent, 2);
                assert_eq!(lines[0].runs[0].text, "First verse line");
                assert_eq!(lines[1].indent, 4);
                assert_eq!(lines[1].runs[0].text, "Indented second line");
            }
            other => panic!("expected Preformatted, got {other:?}"),
        }

        // Table with caption, header association, and colspan
        match &stream.blocks[7].kind {
            BlockKind::Table(t) => {
                assert_eq!(t.caption.as_deref(), Some("Tide table"));
                assert!(t.complex);
                assert_eq!(t.rows.len(), 1);
                assert_eq!(t.rows[0].fields.len(), 2);
                assert_eq!(t.rows[0].fields[0].header.as_deref(), Some("Time"));
                assert_eq!(t.rows[0].fields[0].value, "Low tide");
            }
            other => panic!("expected Table, got {other:?}"),
        }

        // Figure with local image, caption, and alt
        match &stream.blocks[8].kind {
            BlockKind::Figure(f) => {
                assert_eq!(f.figure_id, "fig-west");
                assert_eq!(f.image_path.as_deref(), Some("OEBPS/images/bank.png"));
                assert_eq!(f.alt.as_deref(), Some("Stakes beside the waterline"));
                let cap: String = f.caption.iter().map(|r| r.text.as_str()).collect();
                assert_eq!(cap, "Figure 4. West bank.");
            }
            other => panic!("expected Figure, got {other:?}"),
        }

        // Note target (EPUB semantics + DPUB-ARIA, same shape as WrOS exported footnotes)
        assert_eq!(stream.notes.len(), 1);
        assert_eq!(stream.notes[0].id, "fn-1");
        assert_eq!(stream.notes[0].blocks.len(), 1);
    }

    #[test]
    fn ignores_scripts_forms_remote_images_and_external_links_and_keeps_rtl_and_anchors_stable() {
        let xhtml = r##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
<body>
  <script>evil()</script>
  <form><input value="secret"/><button>Go</button></form>
  <iframe src="https://example.invalid/frame">nope</iframe>
  <p>See <a href="ch2.xhtml#sec">inside</a> and <a href="https://example.invalid/out">outside</a>.</p>
  <p>שלום 123 world Cafe&#x0301;</p>
  <figure><img src="https://example.invalid/pic.png" alt="Remote alt"/></figure>
</body>
</html>"##.as_bytes();

        let entries: std::collections::HashSet<String> =
            ["OEBPS/ch1.xhtml".to_owned(), "OEBPS/ch2.xhtml".to_owned()]
                .into_iter()
                .collect();

        let s1 = parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            std::str::from_utf8(xhtml).unwrap(),
            false,
            &entries,
        )
        .unwrap();
        let s2 = parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            std::str::from_utf8(xhtml).unwrap(),
            false,
            &entries,
        )
        .unwrap();
        // Anchors and full stream are deterministic across parses.
        assert_eq!(s1, s2);

        // Internal link is navigable; external link keeps text with link: None.
        match &s1.blocks[0].kind {
            BlockKind::Paragraph { runs } => {
                let inside = runs.iter().find(|r| r.text == "inside").unwrap();
                assert_eq!(
                    inside.link,
                    Some(LinkTarget {
                        path: "OEBPS/ch2.xhtml".into(),
                        fragment: Some("sec".into()),
                    })
                );
                let outside = runs.iter().find(|r| r.text == "outside").unwrap();
                assert_eq!(outside.link, None);
            }
            other => panic!("expected Paragraph, got {other:?}"),
        }

        // Hebrew RTL kept in logical order + NFD normalized to NFC.
        match &s1.blocks[1].kind {
            BlockKind::Paragraph { runs } => {
                assert_eq!(runs[0].text, "שלום 123 world Café");
            }
            other => panic!("expected Paragraph, got {other:?}"),
        }

        // Remote image ignored (image_path: None), alt preserved.
        match &s1.blocks[2].kind {
            BlockKind::Figure(f) => {
                assert_eq!(f.image_path, None);
                assert_eq!(f.alt.as_deref(), Some("Remote alt"));
            }
            other => panic!("expected Figure, got {other:?}"),
        }
    }

    #[test]
    fn detects_fixed_layout_overrides_and_single_picture_svg_page() {
        let opf = br##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>Plates</dc:title>
    <meta property="rendition:layout">pre-paginated</meta>
  </metadata>
  <manifest>
    <item id="p1" href="p1.xhtml" media-type="application/xhtml+xml"/>
    <item id="p2" href="p2.xhtml" media-type="application/xhtml+xml"/>
    <item id="img" href="plate.jpg" media-type="image/jpeg"/>
  </manifest>
  <spine>
    <itemref idref="p1"/>
    <itemref idref="p2" properties="rendition:layout-reflowable"/>
  </spine>
</package>"##;
        let svg_page = br##"<html xmlns="http://www.w3.org/1999/xhtml"><body>
          <svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
            <image xlink:href="plate.jpg"/>
          </svg>
        </body></html>"##;
        let bytes = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/content.opf", opf, CompressionMethod::Deflated),
            ("OEBPS/p1.xhtml", svg_page, CompressionMethod::Deflated),
            (
                "OEBPS/p2.xhtml",
                b"<html><body><p>Reflowable override.</p></body></html>",
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/plate.jpg",
                b"\xff\xd8\xff",
                CompressionMethod::Stored,
            ),
        ]);
        let mut reader = EpubReader::open(Cursor::new(bytes)).unwrap();
        assert!(reader.package().fixed_layout);
        assert!(reader.package().is_fixed_layout(0));
        assert!(!reader.package().is_fixed_layout(1));

        let page1 = reader.read_spine_item(0).unwrap();
        assert!(matches!(
            page1.layout,
            FixedLayoutKind::SinglePicturePage { ref image_path, .. } if image_path == "OEBPS/plate.jpg"
        ));
        let page2 = reader.read_spine_item(1).unwrap();
        assert_eq!(page2.layout, FixedLayoutKind::Reflowable);
    }

    #[test]
    fn complex_svg_keeps_its_caption_instead_of_rendering_part_of_the_page() {
        let xhtml = r#"<html><body><svg xmlns="http://www.w3.org/2000/svg">
            <title>Diagram of the tide</title><image href="bank.png"/><path d="M0 0 L2 3"/>
            <script>not part of the caption</script></svg></body></html>"#;
        let chapter = parse_xhtml_chapter(
            "chapter.xhtml",
            xhtml,
            true,
            &["bank.png".into()].into_iter().collect(),
        )
        .unwrap();
        assert_eq!(chapter.layout, FixedLayoutKind::FixedText);
        let BlockKind::Figure(figure) = &chapter.blocks[0].kind else {
            panic!("SVG text alternative")
        };
        assert_eq!(figure.alt.as_deref(), Some("Diagram of the tide"));
        assert!(figure.image_path.is_none());
    }

    #[test]
    fn image_archive_entries_are_manifest_checked_crc_checked_and_size_bounded() {
        let opf = br#"<package version="3.0"><metadata/><manifest>
            <item id="ch" href="ch.xhtml" media-type="application/xhtml+xml"/>
            <item id="png" href="bank.png" media-type="image/png"/>
            <item id="over" href="over.png" media-type="image/png"/>
          </manifest><spine><itemref idref="ch"/></spine></package>"#;
        let data = [151, 129, 144, 156, 7, 80];
        let mut bytes = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/content.opf", opf, CompressionMethod::Deflated),
            (
                "OEBPS/ch.xhtml",
                b"<html><body>test</body></html>",
                CompressionMethod::Stored,
            ),
            ("OEBPS/bank.png", &data, CompressionMethod::Stored),
            (
                "OEBPS/over.png",
                &vec![0; limits::MAX_IMAGE_BYTES + 1],
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/unlisted.png",
                b"not declared",
                CompressionMethod::Stored,
            ),
        ]);
        let mut reader = EpubReader::open(Cursor::new(&bytes)).unwrap();
        assert_eq!(
            reader
                .read_image_checked("OEBPS/bank.png", &|| Ok(()))
                .unwrap(),
            (data.to_vec(), "image/png")
        );
        assert!(
            reader
                .read_image_checked("OEBPS/unlisted.png", &|| Ok(()))
                .is_err()
        );
        assert_eq!(
            reader.read_image_checked("OEBPS/over.png", &|| Ok(())),
            Err(EpubError::LimitExceeded(LimitKind::ImageBytes))
        );
        let offset = bytes
            .windows(data.len())
            .position(|slice| slice == data)
            .unwrap();
        bytes[offset] ^= 1;
        let mut reader = EpubReader::open(Cursor::new(&bytes)).unwrap();
        assert!(matches!(
            reader.read_image_checked("OEBPS/bank.png", &|| Ok(())),
            Err(EpubError::Damaged(_))
        ));
    }

    #[test]
    fn enforces_every_xhtml_limit_at_and_over_boundary() {
        let entries: std::collections::HashSet<String> =
            ["OEBPS/ch1.xhtml".to_owned()].into_iter().collect();

        // 1. Table cells: 1,024 accepted, 1,025 refused.
        let mk_table = |n: usize| {
            format!(
                "<html><body><table><tr>{}</tr></table></body></html>",
                "<td>x</td>".repeat(n)
            )
        };
        assert!(
            parse_xhtml_chapter(
                "OEBPS/ch1.xhtml",
                &mk_table(limits::MAX_TABLE_CELLS),
                false,
                &entries
            )
            .is_ok()
        );
        assert_eq!(
            parse_xhtml_chapter(
                "OEBPS/ch1.xhtml",
                &mk_table(limits::MAX_TABLE_CELLS + 1),
                false,
                &entries
            )
            .unwrap_err(),
            EpubError::LimitExceeded(LimitKind::TableCells)
        );

        // 2. XML attributes: 64 accepted, 65 refused.
        let mk_attrs = |n: usize| {
            let mut s = String::from("<html><body><p");
            for i in 0..n {
                s.push_str(&format!(" a{i}=\"1\""));
            }
            s.push_str(">hi</p></body></html>");
            s
        };
        assert!(
            parse_xhtml_chapter(
                "OEBPS/ch1.xhtml",
                &mk_attrs(limits::MAX_XML_ATTRIBUTES),
                false,
                &entries
            )
            .is_ok()
        );
        assert_eq!(
            parse_xhtml_chapter(
                "OEBPS/ch1.xhtml",
                &mk_attrs(limits::MAX_XML_ATTRIBUTES + 1),
                false,
                &entries
            )
            .unwrap_err(),
            EpubError::LimitExceeded(LimitKind::XmlAttributes)
        );

        // 3. Links and IDs combined: 8,192 accepted, 8,193 refused.
        let mk_ids = |n: usize| {
            let mut s = String::from("<html><body>");
            for i in 0..n {
                s.push_str(&format!("<span id=\"i{i}\"/>"));
            }
            s.push_str("</body></html>");
            s
        };
        assert!(
            parse_xhtml_chapter(
                "OEBPS/ch1.xhtml",
                &mk_ids(limits::MAX_LINKS_AND_IDS),
                false,
                &entries
            )
            .is_ok()
        );
        assert_eq!(
            parse_xhtml_chapter(
                "OEBPS/ch1.xhtml",
                &mk_ids(limits::MAX_LINKS_AND_IDS + 1),
                false,
                &entries
            )
            .unwrap_err(),
            EpubError::LimitExceeded(LimitKind::LinksAndIds)
        );

        // 4. Normalized text/run bytes: > 4 MiB refused (using table colspan expansion to exceed 4 MiB from small input).
        let big_cell = "a".repeat(20_000);
        let big_table = format!(
            "<html><body><table><tr>{}</tr></table></body></html>",
            format!("<td colspan=\"50\">{big_cell}</td>").repeat(5)
        );
        assert_eq!(
            parse_xhtml_chapter("OEBPS/ch1.xhtml", &big_table, false, &entries).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::NormalizedItemBytes)
        );

        // 5. XHTML decompressed item cap: > 2 MiB refused by EpubReader::read_spine_item.
        let huge_ch = format!(
            "<html><body><p>{}</p></body></html>",
            "x".repeat(limits::MAX_XHTML_ITEM_BYTES + 100)
        );
        let z_big = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                MINIMAL_OPF_V3,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/text/ch1.xhtml",
                huge_ch.as_bytes(),
                CompressionMethod::Deflated,
            ),
        ]);
        let mut r = EpubReader::open(Cursor::new(z_big)).unwrap();
        assert_eq!(
            r.read_spine_item(0).unwrap_err(),
            EpubError::LimitExceeded(LimitKind::XhtmlItemBytes)
        );

        // 6. Cumulative 64 MiB book-scan budget: reading a ~1.5 MiB chapter 44 times exceeds 64 MiB.
        let med_ch = format!("<html><body><p>{}</p></body></html>", "y".repeat(1_600_000));
        let z_scan = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                CONTAINER_XML,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                MINIMAL_OPF_V3,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/text/ch1.xhtml",
                med_ch.as_bytes(),
                CompressionMethod::Deflated,
            ),
        ]);
        let mut r = EpubReader::open(Cursor::new(z_scan)).unwrap();
        let mut hit_scan_limit = false;
        for _ in 0..45 {
            match r.read_spine_item(0) {
                Ok(_) => {}
                Err(EpubError::LimitExceeded(LimitKind::BookScanBytes)) => {
                    hit_scan_limit = true;
                    break;
                }
                Err(other) => panic!("unexpected error: {other:?}"),
            }
        }
        assert!(hit_scan_limit, "expected BookScanBytes limit to trigger");
    }

    #[test]
    fn reads_wros_exported_epub_with_footnotes_and_dpub_aria_notes() {
        // 1. Separate pure EPUB 3 (epub:type only) and pure DPUB-ARIA (role only) notes.
        let xhtml = r##"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <p>Claim one<a epub:type="noteref" href="#e3-fn">[1]</a> and claim two<a role="doc-noteref" href="#aria-en">[2]</a>.</p>
  <aside id="e3-fn" epub:type="footnote"><p>EPUB 3 note body.</p></aside>
  <aside id="aria-en" role="doc-endnote"><p>DPUB-ARIA endnote body.</p></aside>
</body>
</html>"##;
        let opf = r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="uid">urn:uuid:notes-test</dc:identifier><dc:title>Notes</dc:title></metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#;
        let container = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
        let nav = br#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">Ch 1</a></li></ol></nav></body></html>"#;
        let bytes = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                container,
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                opf.as_bytes(),
                CompressionMethod::Deflated,
            ),
            ("OEBPS/nav.xhtml", nav, CompressionMethod::Deflated),
            (
                "OEBPS/ch1.xhtml",
                xhtml.as_bytes(),
                CompressionMethod::Deflated,
            ),
        ]);
        let mut reader = EpubReader::open(Cursor::new(bytes)).expect("open notes epub");
        let ch = reader.read_spine_item(0).expect("read notes chapter");
        let BlockKind::Paragraph { runs } = &ch.blocks[0].kind else {
            panic!("expected paragraph");
        };
        let noterefs: Vec<_> = runs.iter().filter(|r| r.is_note_ref).collect();
        assert_eq!(noterefs.len(), 2);
        assert_eq!(
            noterefs[0]
                .link
                .as_ref()
                .and_then(|l| l.fragment.as_deref()),
            Some("e3-fn")
        );
        assert_eq!(
            noterefs[1]
                .link
                .as_ref()
                .and_then(|l| l.fragment.as_deref()),
            Some("aria-en")
        );
        let note_ids: Vec<&str> = ch.notes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(note_ids, vec!["e3-fn", "aria-en"]);

        // 2. Real WrOS-exported EPUB with footnotes (see docs/EPUB_FOOTNOTES.md).
        let temp = tempfile::tempdir().expect("tempdir");
        let dir = temp.path();
        std::fs::create_dir_all(dir.join("manuscript/01-Act-One/01-Chapter-One")).unwrap();
        std::fs::write(
            dir.join("novel.toml"),
            "title = \"Tide Notes\"\nauthor = \"Ada Quill\"\npart_label = \"Act\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("manuscript/01-Act-One/01-Chapter-One/01-Scene-One.md"),
            "The gauge dipped[^tide].\n\n[^tide]: Measured at low water.\n",
        )
        .unwrap();
        let project = crate::project::Project::load(&dir).expect("load temp project");
        let opts = crate::export::ExportOptions {
            docx: false,
            pdf: false,
            epub: true,
            markdown: false,
            paperback: false,
            paperback_pdf: false,
            trim: None,
            parts: None,
            scope: crate::export::Scope::Whole,
        };
        let exported = crate::export::export(&project, &opts).expect("export epub");
        let epub_path = exported
            .files
            .iter()
            .find(|p| p.extension().is_some_and(|e| e == "epub"))
            .expect("exported epub path");
        let epub_bytes = std::fs::read(epub_path).expect("read exported epub");

        let mut exported_reader =
            EpubReader::open(Cursor::new(epub_bytes)).expect("open WrOS-exported epub");
        let mut saw_noteref = false;
        let mut saw_note_target = false;
        let spine_len = exported_reader.package().spine.len();
        for idx in 0..spine_len {
            let stream = exported_reader
                .read_spine_item(idx)
                .expect("read exported spine item");
            for blk in &stream.blocks {
                if let BlockKind::Paragraph { runs } = &blk.kind
                    && runs.iter().any(|r| r.is_note_ref)
                {
                    saw_noteref = true;
                }
            }
            for note in &stream.notes {
                if note.id.starts_with("fn-") {
                    let body: String = note
                        .blocks
                        .iter()
                        .filter_map(|b| match &b.kind {
                            BlockKind::Paragraph { runs }
                            | BlockKind::ListItem { runs, .. }
                            | BlockKind::BlockQuote { runs, .. } => {
                                Some(runs.iter().map(|r| r.text.as_str()).collect::<String>())
                            }
                            _ => None,
                        })
                        .collect();
                    if body.contains("Measured at low water.") {
                        saw_note_target = true;
                    }
                }
            }
        }
        assert!(saw_noteref, "expected WrOS-exported noteref run");
        assert!(saw_note_target, "expected WrOS-exported footnote target");
    }

    #[test]
    fn rc36_cr214_033_spine_checkpoint_reports_active_spine_index() {
        let mut reader = EpubReader::open(Cursor::new(minimal_epub())).expect("open");
        assert!(!reader.has_spine_checkpoint(0));
        let _ = reader
            .resume_spine_item(0, &|| Ok(()))
            .expect("resume spine item");
        assert!(reader.has_spine_checkpoint(0));
        assert!(!reader.has_spine_checkpoint(1));
        reader.clear_spine_checkpoint();
        assert!(!reader.has_spine_checkpoint(0));
    }
}
