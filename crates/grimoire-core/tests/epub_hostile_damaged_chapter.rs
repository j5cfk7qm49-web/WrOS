//! Hostile EPUB tests for design requirement 8: a damaged late chapter.
//!
//! A book whose last spine item is damaged (bad UTF-8, unclosed tags past the
//! XML limits, a missing file, or a ZIP CRC mismatch) must still open; earlier
//! chapters must read normally; and reading the damaged chapter must return its
//! own clear typed error.

use std::io::Cursor;

use grimoire_core::epub::limits::MAX_XML_DEPTH;
use grimoire_core::epub::{BlockKind, EpubError, EpubReader, LimitKind};

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    !crc
}

struct ZipEntry<'a> {
    name: &'a str,
    data: &'a [u8],
    crc_override: Option<u32>,
}

/// Minimal stored-ZIP builder so tests can construct exact EPUB archives,
/// including entries with deliberately corrupted CRC-32 values.
fn build_stored_zip(entries: &[ZipEntry<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for entry in entries {
        let offset = out.len() as u32;
        let name = entry.name.as_bytes();
        let len = entry.data.len() as u32;
        let crc = entry.crc_override.unwrap_or_else(|| crc32(entry.data));

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name);
        out.extend_from_slice(entry.data);

        // Central directory file header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes()); // flags
        central.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        central.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central.extend_from_slice(&0u16.to_le_bytes()); // mod date
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&len.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central.extend_from_slice(&0u16.to_le_bytes()); // disk start
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of central directory record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

const CONTAINER_XML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;

const CONTENT_OPF: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:damaged-late-chapter-test</dc:identifier>
    <dc:title>Three Chapters</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch3" href="ch3.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
    <itemref idref="ch3"/>
  </spine>
</package>"#;

const CH1_XHTML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
  <head><title>Chapter 1</title></head>
  <body><p>First chapter reads cleanly.</p></body>
</html>"#;

const CH2_XHTML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
  <head><title>Chapter 2</title></head>
  <body><p>Second chapter also reads cleanly.</p></body>
</html>"#;

fn build_three_chapter_epub(ch3: Option<(&[u8], Option<u32>)>) -> Vec<u8> {
    let mut entries = vec![
        ZipEntry {
            name: "mimetype",
            data: b"application/epub+zip",
            crc_override: None,
        },
        ZipEntry {
            name: "META-INF/container.xml",
            data: CONTAINER_XML,
            crc_override: None,
        },
        ZipEntry {
            name: "OEBPS/content.opf",
            data: CONTENT_OPF,
            crc_override: None,
        },
        ZipEntry {
            name: "OEBPS/ch1.xhtml",
            data: CH1_XHTML,
            crc_override: None,
        },
        ZipEntry {
            name: "OEBPS/ch2.xhtml",
            data: CH2_XHTML,
            crc_override: None,
        },
    ];
    if let Some((data, crc_override)) = ch3 {
        entries.push(ZipEntry {
            name: "OEBPS/ch3.xhtml",
            data,
            crc_override,
        });
    }
    build_stored_zip(&entries)
}

fn stream_text(stream: &grimoire_core::epub::ChapterStream) -> String {
    stream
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
        .collect::<Vec<_>>()
        .join("\n")
}

fn assert_earlier_chapters_read_normally(reader: &mut EpubReader<Cursor<Vec<u8>>>) {
    assert_eq!(reader.package().spine.len(), 3);
    let ch1 = match reader.read_spine_item(0) {
        Ok(stream) => stream,
        Err(err) => panic!("chapter 1 should read normally: {err:?}"),
    };
    assert!(
        stream_text(&ch1).contains("First chapter reads cleanly."),
        "unexpected chapter 1 text: {}",
        stream_text(&ch1)
    );
    let ch2 = match reader.read_spine_item(1) {
        Ok(stream) => stream,
        Err(err) => panic!("chapter 2 should read normally: {err:?}"),
    };
    assert!(
        stream_text(&ch2).contains("Second chapter also reads cleanly."),
        "unexpected chapter 2 text: {}",
        stream_text(&ch2)
    );
}

#[test]
fn hostile_damaged_late_chapter_bad_utf8() {
    let bad_utf8: &[u8] =
        b"<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>bad \xff\xfe bytes</p></body></html>";
    let epub = build_three_chapter_epub(Some((bad_utf8, None)));
    let mut reader = EpubReader::open(Cursor::new(epub)).expect("book should still open");
    assert_earlier_chapters_read_normally(&mut reader);

    let err = reader
        .read_spine_item(2)
        .expect_err("bad UTF-8 late chapter must fail");
    assert!(
        matches!(err, EpubError::Damaged(_)),
        "expected EpubError::Damaged for bad UTF-8, got {err:?}"
    );
    assert!(
        err.to_string().to_lowercase().contains("utf-8"),
        "error message should mention UTF-8: {err}"
    );
}

#[test]
fn hostile_damaged_late_chapter_unclosed_tags_past_xml_depth_limit() {
    let mut deep = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body>",
    );
    for _ in 0..=MAX_XML_DEPTH {
        deep.push_str("<div>");
    }
    deep.push_str("unclosed");
    let epub = build_three_chapter_epub(Some((deep.as_bytes(), None)));
    let mut reader = EpubReader::open(Cursor::new(epub)).expect("book should still open");
    assert_earlier_chapters_read_normally(&mut reader);

    let err = reader
        .read_spine_item(2)
        .expect_err("unclosed tags past MAX_XML_DEPTH must fail");
    assert_eq!(err, EpubError::LimitExceeded(LimitKind::XmlDepth));
}

#[test]
fn hostile_damaged_late_chapter_missing_file() {
    let epub = build_three_chapter_epub(None);
    let mut reader = EpubReader::open(Cursor::new(epub)).expect("book should still open");
    assert_earlier_chapters_read_normally(&mut reader);

    let err = reader
        .read_spine_item(2)
        .expect_err("missing late chapter file must fail");
    assert!(
        matches!(err, EpubError::Damaged(_)),
        "expected EpubError::Damaged for missing spine file, got {err:?}"
    );
    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("missing") || msg.contains("ch3.xhtml"),
        "error message should identify missing chapter: {err}"
    );
}

#[test]
fn hostile_damaged_late_chapter_crc_mismatch() {
    let ch3 = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><body><p>Corrupted CRC.</p></body></html>"#;
    let bad_crc = crc32(ch3) ^ 0xdead_beef;
    let epub = build_three_chapter_epub(Some((ch3, Some(bad_crc))));
    let mut reader = EpubReader::open(Cursor::new(epub)).expect("book should still open");
    assert_earlier_chapters_read_normally(&mut reader);

    let err = reader
        .read_spine_item(2)
        .expect_err("CRC mismatch on late chapter must fail");
    assert!(
        matches!(err, EpubError::Damaged(_)),
        "expected EpubError::Damaged for CRC mismatch, got {err:?}"
    );
    let msg = err.to_string().to_lowercase();
    assert!(
        msg.contains("crc") || msg.contains("checksum") || msg.contains("corrupt"),
        "error message should mention CRC/checksum: {err}"
    );
}
