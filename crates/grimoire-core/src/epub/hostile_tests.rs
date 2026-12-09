use std::collections::HashSet;
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Instant;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::chapter::parse_xhtml_chapter;
use super::layout::{ChapterLayout, LayoutOptions};
use super::limits::{self, EpubError, LimitKind};
use super::{EpubReader, open_package};

fn build_zip(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut buf);
        for (name, data, method) in entries {
            let options = SimpleFileOptions::default().compression_method(*method);
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    buf.into_inner()
}

fn build_zip_owned(entries: &[(String, Vec<u8>, CompressionMethod)]) -> Vec<u8> {
    let refs: Vec<(&str, &[u8], CompressionMethod)> = entries
        .iter()
        .map(|(n, d, m)| (n.as_str(), d.as_slice(), *m))
        .collect();
    build_zip(&refs)
}

const CONTAINER_XML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;

const MINIMAL_OPF: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:hostile-test</dc:identifier>
    <dc:title>Hostile Test Book</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
  </spine>
</package>"#;

const MINIMAL_CH1: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
  <head><title>Ch 1</title></head>
  <body><p>Hello world.</p></body>
</html>"#;

fn minimal_epub_bytes() -> Vec<u8> {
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
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ])
}

fn find_eocd(bytes: &[u8]) -> usize {
    bytes
        .windows(4)
        .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
        .unwrap()
}

// ============================================================================
// 1. One test per limit in limits.rs (just under/at -> Ok, just over -> Err)
// ============================================================================

#[test]
fn limit_archive_bytes_under_and_over() {
    struct VirtualArchive {
        local_data: Vec<u8>,
        tail: Vec<u8>, // central directory + EOCD placed at total_len - tail.len()
        total_len: u64,
        pos: u64,
    }
    impl Read for VirtualArchive {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let tail_start = self.total_len - (self.tail.len() as u64);
            let mut written = 0;
            while written < buf.len() && self.pos < self.total_len {
                let b = if (self.pos as usize) < self.local_data.len() {
                    self.local_data[self.pos as usize]
                } else if self.pos >= tail_start {
                    self.tail[(self.pos - tail_start) as usize]
                } else {
                    0
                };
                buf[written] = b;
                written += 1;
                self.pos += 1;
            }
            Ok(written)
        }
    }
    impl Seek for VirtualArchive {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
            let next = match pos {
                SeekFrom::Start(p) => p,
                SeekFrom::End(off) => (self.total_len as i64 + off) as u64,
                SeekFrom::Current(off) => (self.pos as i64 + off) as u64,
            };
            self.pos = next;
            Ok(self.pos)
        }
    }

    let base = minimal_epub_bytes();
    let eocd_pos = find_eocd(&base);
    let cd_offset =
        u32::from_le_bytes(base[eocd_pos + 16..eocd_pos + 20].try_into().unwrap()) as usize;
    let cd_size =
        u32::from_le_bytes(base[eocd_pos + 12..eocd_pos + 16].try_into().unwrap()) as usize;
    let local_data = base[..cd_offset].to_vec();
    let mut tail = base[cd_offset..].to_vec();
    let new_cd_offset = (limits::MAX_ARCHIVE_BYTES as usize - tail.len()) as u32;
    tail[cd_size + 16..cd_size + 20].copy_from_slice(&new_cd_offset.to_le_bytes());

    // At exact MAX_ARCHIVE_BYTES (128 MiB): succeeds.
    let at_limit = VirtualArchive {
        local_data: local_data.clone(),
        tail: tail.clone(),
        total_len: limits::MAX_ARCHIVE_BYTES,
        pos: 0,
    };
    assert!(open_package(at_limit).is_ok());

    // Just over MAX_ARCHIVE_BYTES: fails with LimitKind::ArchiveBytes.
    let over_limit = VirtualArchive {
        local_data,
        tail,
        total_len: limits::MAX_ARCHIVE_BYTES + 1,
        pos: 0,
    };
    assert_eq!(
        open_package(over_limit).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::ArchiveBytes)
    );
}

#[test]
fn limit_zip_entries_under_and_over() {
    let mut entries = vec![
        (
            "mimetype".to_string(),
            b"application/epub+zip".to_vec(),
            CompressionMethod::Stored,
        ),
        (
            "META-INF/container.xml".to_string(),
            CONTAINER_XML.to_vec(),
            CompressionMethod::Stored,
        ),
        (
            "OEBPS/content.opf".to_string(),
            MINIMAL_OPF.to_vec(),
            CompressionMethod::Stored,
        ),
        (
            "OEBPS/ch1.xhtml".to_string(),
            MINIMAL_CH1.to_vec(),
            CompressionMethod::Stored,
        ),
    ];
    for i in 0..(limits::MAX_ZIP_ENTRIES - 4) {
        entries.push((
            format!("OEBPS/d/{i:04}"),
            Vec::new(),
            CompressionMethod::Stored,
        ));
    }
    assert_eq!(entries.len(), limits::MAX_ZIP_ENTRIES);
    let at_limit = build_zip_owned(&entries);
    assert!(open_package(Cursor::new(at_limit)).is_ok());

    entries.push((
        "OEBPS/d/extra".to_string(),
        Vec::new(),
        CompressionMethod::Stored,
    ));
    assert_eq!(entries.len(), limits::MAX_ZIP_ENTRIES + 1);
    let over_limit = build_zip_owned(&entries);
    assert_eq!(
        open_package(Cursor::new(over_limit)).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::ZipEntries)
    );
}

#[test]
fn limit_central_directory_bytes_under_and_over() {
    // Build a valid archive, then pad the last central directory entry comment so cd_size == MAX_CENTRAL_DIR_BYTES.
    let base = minimal_epub_bytes();
    let eocd_pos = find_eocd(&base);
    let cd_size =
        u32::from_le_bytes(base[eocd_pos + 12..eocd_pos + 16].try_into().unwrap()) as usize;
    assert!(cd_size < limits::MAX_CENTRAL_DIR_BYTES as usize);

    // A single central directory entry comment maxes out at 65,535 bytes, so we include enough entries
    // with 65,535-byte comments or adjust EOCD cd_size for the exact boundary.
    // Let's build an archive with 65 entries (65 * ~64 KiB ~= 4.16 MiB) and tune the last entry's
    // comment length to hit MAX_CENTRAL_DIR_BYTES exactly.
    let mut entries = vec![
        (
            "mimetype".to_string(),
            b"application/epub+zip".to_vec(),
            CompressionMethod::Stored,
        ),
        (
            "META-INF/container.xml".to_string(),
            CONTAINER_XML.to_vec(),
            CompressionMethod::Stored,
        ),
        (
            "OEBPS/content.opf".to_string(),
            MINIMAL_OPF.to_vec(),
            CompressionMethod::Stored,
        ),
        (
            "OEBPS/ch1.xhtml".to_string(),
            MINIMAL_CH1.to_vec(),
            CompressionMethod::Stored,
        ),
    ];
    for i in 0..64 {
        entries.push((
            format!("OEBPS/pad/{i:02}"),
            Vec::new(),
            CompressionMethod::Stored,
        ));
    }
    let mut raw = build_zip_owned(&entries);
    let ep = find_eocd(&raw);
    let off = u32::from_le_bytes(raw[ep + 16..ep + 20].try_into().unwrap()) as usize;
    let cur_cd = u32::from_le_bytes(raw[ep + 12..ep + 16].try_into().unwrap()) as usize;
    let needed = (limits::MAX_CENTRAL_DIR_BYTES as usize) - cur_cd;

    // Walk CD entries and add comments up to `needed` bytes.
    let mut new_cd = Vec::with_capacity(limits::MAX_CENTRAL_DIR_BYTES as usize);
    let mut pos = off;
    let mut remaining = needed;
    while pos < ep {
        let nl = u16::from_le_bytes(raw[pos + 28..pos + 30].try_into().unwrap()) as usize;
        let el = u16::from_le_bytes(raw[pos + 30..pos + 32].try_into().unwrap()) as usize;
        let cl = u16::from_le_bytes(raw[pos + 32..pos + 34].try_into().unwrap()) as usize;
        let entry_end = pos + 46 + nl + el + cl;
        let add = remaining.min(65_535 - cl);
        remaining -= add;
        let mut hdr = raw[pos..entry_end].to_vec();
        let new_cl = (cl + add) as u16;
        hdr[32..34].copy_from_slice(&new_cl.to_le_bytes());
        hdr.resize(hdr.len() + add, b'c');
        new_cd.extend_from_slice(&hdr);
        pos = entry_end;
    }
    assert_eq!(remaining, 0);
    assert_eq!(new_cd.len(), limits::MAX_CENTRAL_DIR_BYTES as usize);

    let mut at_limit = raw[..off].to_vec();
    at_limit.extend_from_slice(&new_cd);
    let mut eocd = raw[ep..].to_vec();
    eocd[12..16].copy_from_slice(&(limits::MAX_CENTRAL_DIR_BYTES as u32).to_le_bytes());
    at_limit.extend_from_slice(&eocd);
    assert!(open_package(Cursor::new(at_limit)).is_ok());

    // Over limit by 1 byte:
    let over_cd: u32 = (limits::MAX_CENTRAL_DIR_BYTES as u32) + 1;
    raw[ep + 12..ep + 16].copy_from_slice(&over_cd.to_le_bytes());
    assert_eq!(
        open_package(Cursor::new(raw)).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::CentralDirectoryBytes)
    );
}

#[test]
fn limit_path_bytes_under_and_over() {
    let exact = format!(
        "OEBPS/{}",
        "p".repeat(limits::MAX_PATH_BYTES - "OEBPS/".len())
    );
    assert_eq!(exact.len(), limits::MAX_PATH_BYTES);
    let at_limit = build_zip(&[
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
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        (&exact, b"ok", CompressionMethod::Stored),
    ]);
    assert!(open_package(Cursor::new(at_limit)).is_ok());

    let too_long = format!(
        "OEBPS/{}",
        "p".repeat(limits::MAX_PATH_BYTES + 1 - "OEBPS/".len())
    );
    let over_limit = build_zip(&[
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
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        (&too_long, b"no", CompressionMethod::Stored),
    ]);
    assert_eq!(
        open_package(Cursor::new(over_limit)).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::PathBytes)
    );
}

#[test]
fn limit_package_file_bytes_under_and_over() {
    let base_opf = String::from_utf8_lossy(MINIMAL_OPF);
    let pad_len = limits::MAX_PACKAGE_FILE_BYTES - base_opf.len() - "<!--  -->".len();
    let opf_at = format!("{base_opf}<!-- {} -->", " ".repeat(pad_len));
    assert_eq!(opf_at.len(), limits::MAX_PACKAGE_FILE_BYTES);
    let at_limit = build_zip(&[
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
            opf_at.as_bytes(),
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert!(open_package(Cursor::new(at_limit)).is_ok());

    let opf_over = format!("{opf_at} ");
    assert_eq!(opf_over.len(), limits::MAX_PACKAGE_FILE_BYTES + 1);
    let over_limit = build_zip(&[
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
            opf_over.as_bytes(),
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert_eq!(
        open_package(Cursor::new(over_limit)).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::PackageFileBytes)
    );
}

#[test]
fn limit_xhtml_item_bytes_under_and_over() {
    let prefix = r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><p>"#;
    let suffix = r#"</p></body></html>"#;
    let body_at = "x".repeat(limits::MAX_XHTML_ITEM_BYTES - prefix.len() - suffix.len());
    let xhtml_at = format!("{prefix}{body_at}{suffix}");
    assert_eq!(xhtml_at.len(), limits::MAX_XHTML_ITEM_BYTES);

    let at_limit = build_zip(&[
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
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        (
            "OEBPS/ch1.xhtml",
            xhtml_at.as_bytes(),
            CompressionMethod::Deflated,
        ),
    ]);
    let mut reader = EpubReader::open(Cursor::new(at_limit)).unwrap();
    assert!(reader.read_spine_item(0).is_ok());

    let xhtml_over = format!("{prefix}{} {suffix}", body_at);
    assert_eq!(xhtml_over.len(), limits::MAX_XHTML_ITEM_BYTES + 1);
    let over_limit = build_zip(&[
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
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        (
            "OEBPS/ch1.xhtml",
            xhtml_over.as_bytes(),
            CompressionMethod::Deflated,
        ),
    ]);
    let mut reader = EpubReader::open(Cursor::new(over_limit)).unwrap();
    assert_eq!(
        reader.read_spine_item(0).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::XhtmlItemBytes)
    );
}

#[test]
fn limit_image_bytes_under_and_over() {
    let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:img-limit</dc:identifier>
    <dc:title>Img</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="img" href="img.png" media-type="image/png"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#;

    let img_at = vec![0u8; limits::MAX_IMAGE_BYTES];
    let at_limit = build_zip(&[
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
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ("OEBPS/img.png", &img_at, CompressionMethod::Deflated),
    ]);
    let mut reader = EpubReader::open(Cursor::new(at_limit)).unwrap();
    assert_eq!(
        reader
            .read_image_checked("OEBPS/img.png", &|| Ok(()))
            .unwrap()
            .0
            .len(),
        limits::MAX_IMAGE_BYTES
    );

    let img_over = vec![0u8; limits::MAX_IMAGE_BYTES + 1];
    let over_limit = build_zip(&[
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
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ("OEBPS/img.png", &img_over, CompressionMethod::Deflated),
    ]);
    let mut reader = EpubReader::open(Cursor::new(over_limit)).unwrap();
    assert_eq!(
        reader
            .read_image_checked("OEBPS/img.png", &|| Ok(()))
            .unwrap_err(),
        EpubError::LimitExceeded(LimitKind::ImageBytes)
    );
}

#[test]
fn limit_spine_items_under_and_over() {
    let make_opf = |count: usize| {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:spine</dc:identifier>
    <dc:title>Spine</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine>"#,
        );
        for _ in 0..count {
            s.push_str(r#"<itemref idref="ch1"/>"#);
        }
        s.push_str("</spine></package>");
        s
    };

    let opf_at = make_opf(limits::MAX_SPINE_ITEMS);
    let at_limit = build_zip(&[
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
            opf_at.as_bytes(),
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert_eq!(
        open_package(Cursor::new(at_limit)).unwrap().spine.len(),
        limits::MAX_SPINE_ITEMS
    );

    let opf_over = make_opf(limits::MAX_SPINE_ITEMS + 1);
    let over_limit = build_zip(&[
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
            opf_over.as_bytes(),
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert_eq!(
        open_package(Cursor::new(over_limit)).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::SpineItems)
    );
}

#[test]
fn limit_uncompressed_archive_bytes_under_and_over() {
    // 64 deflated entries of 8 MiB zeros = 512 MiB total uncompressed; subtract base entry sizes
    // from the last entry so total == MAX_UNCOMPRESSED_ARCHIVE_BYTES.
    let base_sum =
        b"application/epub+zip".len() + CONTAINER_XML.len() + MINIMAL_OPF.len() + MINIMAL_CH1.len();
    let chunk = vec![0u8; 8 * 1024 * 1024];
    let last_len = 8 * 1024 * 1024 - base_sum;

    let mut entries = vec![
        (
            "mimetype".to_string(),
            b"application/epub+zip".to_vec(),
            CompressionMethod::Stored,
        ),
        (
            "META-INF/container.xml".to_string(),
            CONTAINER_XML.to_vec(),
            CompressionMethod::Deflated,
        ),
        (
            "OEBPS/content.opf".to_string(),
            MINIMAL_OPF.to_vec(),
            CompressionMethod::Deflated,
        ),
        (
            "OEBPS/ch1.xhtml".to_string(),
            MINIMAL_CH1.to_vec(),
            CompressionMethod::Deflated,
        ),
    ];
    for i in 0..63 {
        entries.push((
            format!("OEBPS/z/{i:02}.bin"),
            chunk.clone(),
            CompressionMethod::Deflated,
        ));
    }
    entries.push((
        "OEBPS/z/63.bin".to_string(),
        vec![0u8; last_len],
        CompressionMethod::Deflated,
    ));

    let at_limit = build_zip_owned(&entries);
    assert!(open_package(Cursor::new(at_limit)).is_ok());

    entries.push((
        "OEBPS/z/over.bin".to_string(),
        vec![0u8; 1],
        CompressionMethod::Stored,
    ));
    let over_limit = build_zip_owned(&entries);
    assert_eq!(
        open_package(Cursor::new(over_limit)).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::UncompressedArchiveBytes)
    );
}

#[test]
fn limit_book_scan_bytes_under_and_over() {
    // Build 33 chapters of ~1.99 MiB each so 32 chapters fit under 64 MiB and the 33rd exceeds it.
    let prefix = r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><p>"#;
    let suffix = r#"</p></body></html>"#;
    let ch_len = 2_000_000usize;
    let ch_body = "a".repeat(ch_len - prefix.len() - suffix.len());
    let ch_bytes = format!("{prefix}{ch_body}{suffix}").into_bytes();

    let mut manifest = String::new();
    let mut spine = String::new();
    let mut entries = vec![
        (
            "mimetype".to_string(),
            b"application/epub+zip".to_vec(),
            CompressionMethod::Stored,
        ),
        (
            "META-INF/container.xml".to_string(),
            CONTAINER_XML.to_vec(),
            CompressionMethod::Deflated,
        ),
    ];
    let n = 34usize;
    for i in 0..n {
        manifest.push_str(&format!(
            r#"<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>"#
        ));
        spine.push_str(&format!(r#"<itemref idref="c{i}"/>"#));
        entries.push((
            format!("OEBPS/c{i}.xhtml"),
            ch_bytes.clone(),
            CompressionMethod::Deflated,
        ));
    }
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:scan</dc:identifier>
    <dc:title>Scan</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>{manifest}</manifest>
  <spine>{spine}</spine>
</package>"#
    );
    entries.push((
        "OEBPS/content.opf".to_string(),
        opf.into_bytes(),
        CompressionMethod::Deflated,
    ));

    let epub = build_zip_owned(&entries);
    let mut reader = EpubReader::open(Cursor::new(epub)).unwrap();
    // Read until just under MAX_BOOK_SCAN_BYTES (64 MiB), then read one more to cross it.
    let mut i = 0;
    loop {
        if reader.decoded_bytes() + (ch_len as u64) > limits::MAX_BOOK_SCAN_BYTES {
            break;
        }
        assert!(reader.read_spine_item(i).is_ok());
        i += 1;
    }
    assert!(reader.decoded_bytes() <= limits::MAX_BOOK_SCAN_BYTES);
    assert_eq!(
        reader.read_spine_item(i).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::BookScanBytes)
    );
}

#[test]
fn limit_xml_depth_under_and_over() {
    let make_xhtml = |depth: usize| {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body>"#,
        );
        let extra = depth - 2; // html (1) -> body (2) -> ...
        for _ in 0..extra {
            s.push_str("<div>");
        }
        s.push_str("<p>ok</p>");
        // Wait: <p> adds 1 more depth, so total depth = 2 + extra + 1 = depth + 1; adjust by -1.
        for _ in 0..extra {
            s.push_str("</div>");
        }
        s.push_str("</body></html>");
        s
    };
    // Total depth of <html><body><div>*(61)<p>ok</p></div>*61</body></html> = 2 + 61 + 1 = 64.
    let at_depth = make_xhtml(limits::MAX_XML_DEPTH - 1);
    assert!(parse_xhtml_chapter("OEBPS/ch1.xhtml", &at_depth, false, &HashSet::new()).is_ok());

    let over_depth = make_xhtml(limits::MAX_XML_DEPTH);
    assert_eq!(
        parse_xhtml_chapter("OEBPS/ch1.xhtml", &over_depth, false, &HashSet::new()).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::XmlDepth)
    );
}

#[test]
fn limit_xml_attributes_under_and_over() {
    let make_xhtml = |count: usize| {
        let attrs: String = (0..count).map(|i| format!(r#" data-a{i}="1""#)).collect();
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><p{attrs}>ok</p></body></html>"#
        )
    };
    assert!(
        parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &make_xhtml(limits::MAX_XML_ATTRIBUTES),
            false,
            &HashSet::new()
        )
        .is_ok()
    );
    assert_eq!(
        parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &make_xhtml(limits::MAX_XML_ATTRIBUTES + 1),
            false,
            &HashSet::new()
        )
        .unwrap_err(),
        EpubError::LimitExceeded(LimitKind::XmlAttributes)
    );
}

#[test]
fn limit_xml_events_under_and_over() {
    // 1 decl + 1 html start + 1 body start + 2*N (<br/> + text? no, just <br/> = 1 event each) + 1 body end + 1 html end + 1 EOF = 6 + N
    let base_events = 6usize;
    let at_count = limits::MAX_XML_EVENTS - base_events;
    let at_xhtml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body>{}</body></html>"#,
        "<br/>".repeat(at_count)
    );
    assert!(parse_xhtml_chapter("OEBPS/ch1.xhtml", &at_xhtml, false, &HashSet::new()).is_ok());

    let over_xhtml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body>{}</body></html>"#,
        "<br/>".repeat(at_count + 1)
    );
    assert_eq!(
        parse_xhtml_chapter("OEBPS/ch1.xhtml", &over_xhtml, false, &HashSet::new()).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::XmlEvents)
    );
}

#[test]
fn limit_normalized_item_bytes_under_and_over() {
    // A 2-byte `<a>x</a>` link adds ~90+ bytes of Run + LinkTarget + NodeAnchor + String overhead
    // in normalized_bytes, so ~40,000 short `<a href="c">x</a>` stays under 2 MiB raw XHTML
    // while crossing MAX_NORMALIZED_ITEM_BYTES (4 MiB).
    // Each `<p>xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx</p>` is 67 raw bytes
    // and charges ~60 bytes of text + node anchor; wait: `<em>x</em>` (10 bytes) creates a Run +
    // RunStyle (~48 bytes) per tag, so 50,000 `<em>x</em>` (~500 KiB raw) stays well under
    // MAX_XHTML_ITEM_BYTES (2 MiB) and MAX_XML_EVENTS (100,000? 30k*3 = 90k events).
    // Use 15,000 `<p><em>x</em></p>`? No, 15,000 * 3 events = 45,000; let's use
    // `<p><em/>...</p>`? Better: `<p>` with 1,500 chars each, or `<b>...</b>` with 120 chars each!
    // Wait: let's check what charges the most normalized_bytes per XML event:
    // Each `<p>...</p>` with 250 chars = 257 raw bytes and ~280 normalized bytes; 16,000 of those
    // is > 4 MiB raw. Instead, `<em>` + 200-char text? No, raw < 2 MiB and normalized > 4 MiB
    // needs > 2x expansion! Entities like `&amp;` (5 bytes -> 1 byte) shrink, whereas each
    // `<p>`/`<li>` or `<span>` with text? Let's use `<b>x</b>`? Each `<b>x</b>` is 8 raw bytes,
    // 3 XML events, and adds Run (String + Vec/struct? `Run.text.len() + size_of::<Run>()`).
    // With 30,000 `<b>x</b>` (240 KiB raw, 90,000 events < 100,000): 30,000 * ~150? Wait:
    // let's check `size_of::<Run>()` + `NodeAnchor`! In `chapter.rs`, `charge_bytes` charges
    // `text.len()` + struct sizes; 15,000 `<b>a</b>` is ~120 KiB raw, let's test 15,000 vs 30,000
    // or include a 100-byte `x` in every 25,000 `<b>...</b>`? No, 100 bytes raw -> 100 bytes text.
    // Wait: `enforces_every_xhtml_limit_at_and_over_boundary` in mod.rs already tests this!
    let make_xhtml = |n: usize| {
        let mut s = String::from(
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body>"#,
        );
        for _ in 0..n {
            s.push_str("<p><span>x</span></p>");
        }
        s.push_str("</body></html>");
        s
    };
    let under = make_xhtml(8_000);
    assert!(under.len() < limits::MAX_XHTML_ITEM_BYTES);
    assert!(parse_xhtml_chapter("OEBPS/ch1.xhtml", &under, false, &HashSet::new()).is_ok());

    let over = make_xhtml(19_500);
    assert!(over.len() < limits::MAX_XHTML_ITEM_BYTES);
    assert_eq!(
        parse_xhtml_chapter("OEBPS/ch1.xhtml", &over, false, &HashSet::new()).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::NormalizedItemBytes)
    );
}

#[test]
fn limit_links_and_ids_under_and_over() {
    let make_xhtml = |count: usize| {
        let spans: String = (0..count)
            .map(|i| format!(r#"<span id="id{i}">x</span>"#))
            .collect();
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><p>{spans}</p></body></html>"#
        )
    };
    assert!(
        parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &make_xhtml(limits::MAX_LINKS_AND_IDS),
            false,
            &HashSet::new()
        )
        .is_ok()
    );
    assert_eq!(
        parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &make_xhtml(limits::MAX_LINKS_AND_IDS + 1),
            false,
            &HashSet::new()
        )
        .unwrap_err(),
        EpubError::LimitExceeded(LimitKind::LinksAndIds)
    );
}

#[test]
fn limit_table_cells_under_and_over() {
    let make_xhtml = |cells: usize| {
        let tds = "<td>x</td>".repeat(cells);
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><table><tr>{tds}</tr></table></body></html>"#
        )
    };
    assert!(
        parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &make_xhtml(limits::MAX_TABLE_CELLS),
            false,
            &HashSet::new()
        )
        .is_ok()
    );
    assert_eq!(
        parse_xhtml_chapter(
            "OEBPS/ch1.xhtml",
            &make_xhtml(limits::MAX_TABLE_CELLS + 1),
            false,
            &HashSet::new()
        )
        .unwrap_err(),
        EpubError::LimitExceeded(LimitKind::TableCells)
    );
}

#[test]
fn limit_layout_memory_bytes_under_and_over() {
    // Each 60-char ASCII paragraph lays out ~1 line + 60 CellMappings (~4 KiB estimated_bytes).
    // 1,000 paragraphs (~4 MiB) fits easily under MAX_LAYOUT_MEMORY_BYTES (16 MiB);
    // 5,000 paragraphs (~20 MiB) exceeds 16 MiB with LayoutOptions::default().
    let make_stream = |paras: usize| {
        let body =
            "<p>aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</p>".repeat(paras);
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body>{body}</body></html>"#
        );
        parse_xhtml_chapter("OEBPS/ch1.xhtml", &xhtml, false, &HashSet::new()).unwrap()
    };

    let under = make_stream(1_000);
    assert!(ChapterLayout::layout_chapter(&under, LayoutOptions::for_width(80)).is_ok());

    let over = make_stream(5_000);
    assert_eq!(
        ChapterLayout::layout_chapter(&over, LayoutOptions::for_width(80)).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::LayoutMemoryBytes)
    );
}

// ============================================================================
// 2. Classic attacks
// ============================================================================

#[test]
fn attack_zip_bomb_refused() {
    let bomb = vec![b'A'; 16 * 1024 * 1024];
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
        (
            "OEBPS/content.opf",
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", &bomb, CompressionMethod::Deflated),
    ]);
    // Archive is tiny on disk (~20 KiB), but reading ch1 stops at MAX_XHTML_ITEM_BYTES.
    assert!(bytes.len() < 64 * 1024);
    let mut reader = EpubReader::open(Cursor::new(bytes)).unwrap();
    assert_eq!(
        reader.read_spine_item(0).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::XhtmlItemBytes)
    );
}

#[test]
fn attack_lying_declared_size_refused() {
    let payload = vec![b' '; limits::MAX_XHTML_ITEM_BYTES + 2048];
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
        (
            "OEBPS/content.opf",
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", &payload, CompressionMethod::Deflated),
    ]);
    // Lie in both local header and central directory: claim uncompressed_size = 64 bytes.
    let name = b"OEBPS/ch1.xhtml";
    let local_pos = bytes.windows(name.len()).position(|w| w == name).unwrap() - 30;
    let cd_pos = bytes.windows(name.len()).rposition(|w| w == name).unwrap() - 46;
    let lie: u32 = 64;
    bytes[local_pos + 22..local_pos + 26].copy_from_slice(&lie.to_le_bytes());
    bytes[cd_pos + 24..cd_pos + 28].copy_from_slice(&lie.to_le_bytes());

    let mut reader = EpubReader::open(Cursor::new(bytes)).unwrap();
    assert_eq!(
        reader.read_spine_item(0).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::XhtmlItemBytes)
    );
}

#[test]
fn attack_path_traversal_absolute_backslash_nul_and_overlong_utf8() {
    for bad_name in [
        "../escape.xhtml",
        "OEBPS/../../escape.xhtml",
        "/etc/x",
        "C:\\evil.xhtml",
        "OEBPS\\ch1.xhtml",
        "OEBPS/ch1\0.xhtml",
    ] {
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
            (
                "OEBPS/content.opf",
                MINIMAL_OPF,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
            (bad_name, b"bad", CompressionMethod::Stored),
        ]);
        assert!(
            matches!(open_package(Cursor::new(bytes)), Err(EpubError::Damaged(_))),
            "expected Damaged for archive path {bad_name:?}"
        );
    }

    // Overlong UTF-8 sequence (0xC0 0xAF for '/') patched directly into ZIP entry name.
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
        (
            "OEBPS/content.opf",
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ("OEBPS/xx.xhtml", b"bad", CompressionMethod::Stored),
    ]);
    let target = b"OEBPS/xx.xhtml";
    let lpos = bytes
        .windows(target.len())
        .position(|w| w == target)
        .unwrap();
    let cpos = bytes
        .windows(target.len())
        .rposition(|w| w == target)
        .unwrap();
    bytes[lpos + 6..lpos + 8].copy_from_slice(&[0xC0, 0xAF]);
    bytes[cpos + 6..cpos + 8].copy_from_slice(&[0xC0, 0xAF]);
    assert!(matches!(
        open_package(Cursor::new(bytes)),
        Err(EpubError::Damaged(_))
    ));

    // Percent-encoded overlong UTF-8 and traversal in OPF href.
    for bad_href in ["%C0%AFetc/passwd", "%2e%2e%2fescape.xhtml"] {
        let opf = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:href</dc:identifier>
    <dc:title>Href</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest><item id="ch1" href="{bad_href}" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#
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
            ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ]);
        assert!(matches!(
            open_package(Cursor::new(z)),
            Err(EpubError::Damaged(_))
        ));
    }
}

#[test]
fn attack_duplicate_entry_names_including_case_and_unicode_twins() {
    // 1. Normalized duplicate (`OEBPS/ch1.xhtml` and `OEBPS/./ch1.xhtml`)
    let exact = build_zip(&[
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
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        (
            "OEBPS/./ch1.xhtml",
            MINIMAL_CH1,
            CompressionMethod::Deflated,
        ),
    ]);
    assert!(matches!(
        open_package(Cursor::new(exact)),
        Err(EpubError::Damaged(_))
    ));

    // 2. Case-only twin
    let case_twin = build_zip(&[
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
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ("OEBPS/CH1.XHTML", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert!(matches!(
        open_package(Cursor::new(case_twin)),
        Err(EpubError::Damaged(_))
    ));

    // 3. Unicode NFC/NFD twin
    let nfc_twin = build_zip(&[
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
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ("OEBPS/caf\u{00e9}.xhtml", b"a", CompressionMethod::Stored),
        ("OEBPS/cafe\u{0301}.xhtml", b"b", CompressionMethod::Stored),
    ]);
    assert!(matches!(
        open_package(Cursor::new(nfc_twin)),
        Err(EpubError::Damaged(_))
    ));
}

#[test]
fn attack_mimetype_missing_compressed_or_wrong() {
    let missing = build_zip(&[
        (
            "META-INF/container.xml",
            CONTAINER_XML,
            CompressionMethod::Deflated,
        ),
        (
            "OEBPS/content.opf",
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert!(matches!(
        open_package(Cursor::new(missing)),
        Err(EpubError::NotAnEpub(_))
    ));

    let compressed = build_zip(&[
        (
            "mimetype",
            b"application/epub+zip",
            CompressionMethod::Deflated,
        ),
        (
            "META-INF/container.xml",
            CONTAINER_XML,
            CompressionMethod::Deflated,
        ),
        (
            "OEBPS/content.opf",
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert!(matches!(
        open_package(Cursor::new(compressed)),
        Err(EpubError::NotAnEpub(_))
    ));

    let wrong = build_zip(&[
        ("mimetype", b"application/pdf", CompressionMethod::Stored),
        (
            "META-INF/container.xml",
            CONTAINER_XML,
            CompressionMethod::Deflated,
        ),
        (
            "OEBPS/content.opf",
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert!(matches!(
        open_package(Cursor::new(wrong)),
        Err(EpubError::NotAnEpub(_))
    ));
}

#[test]
fn attack_container_outside_or_missing_opf() {
    for bad_path in [
        "../outside.opf",
        "/etc/passwd",
        "https://evil.example/content.opf",
        "OEBPS/missing.opf",
    ] {
        let container = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="{bad_path}" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#
        );
        let z = build_zip(&[
            (
                "mimetype",
                b"application/epub+zip",
                CompressionMethod::Stored,
            ),
            (
                "META-INF/container.xml",
                container.as_bytes(),
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                MINIMAL_OPF,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ]);
        assert!(
            matches!(open_package(Cursor::new(z)), Err(EpubError::Damaged(_))),
            "expected Damaged for container full-path {bad_path:?}"
        );
    }
}

#[test]
fn attack_xml_billion_laughs_deep_nesting_and_huge_attribute() {
    let billion_laughs = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE package [
  <!ENTITY lol "lol">
  <!ENTITY lol2 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
]>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:lol</dc:identifier>
    <dc:title>&lol2;</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#;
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
            billion_laughs,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert!(matches!(
        open_package(Cursor::new(z)),
        Err(EpubError::Damaged(_))
    ));

    // Deep nesting in package OPF (> MAX_XML_DEPTH)
    let deep_opf = format!(
        "{}<x/>{}",
        "<a>".repeat(limits::MAX_XML_DEPTH + 1),
        "</a>".repeat(limits::MAX_XML_DEPTH + 1)
    );
    let z_deep = build_zip(&[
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
            deep_opf.as_bytes(),
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert_eq!(
        open_package(Cursor::new(z_deep)).unwrap_err(),
        EpubError::LimitExceeded(LimitKind::XmlDepth)
    );

    // Huge attribute (300 KiB inside MAX_PACKAGE_FILE_BYTES / MAX_XHTML_ITEM_BYTES): bounded, no panic.
    let huge_attr = "a".repeat(300 * 1024);
    let huge_xhtml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><html xmlns="http://www.w3.org/1999/xhtml"><body><p title="{huge_attr}">ok</p></body></html>"#
    );
    let parsed =
        parse_xhtml_chapter("OEBPS/ch1.xhtml", &huge_xhtml, false, &HashSet::new()).unwrap();
    assert_eq!(parsed.blocks.len(), 1);
}

#[test]
fn attack_spine_self_reference_and_non_xhtml() {
    // Repeated spine item pointing to the same manifest entry twice: bounded and readable.
    let repeated_opf = br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:repeat</dc:identifier>
    <dc:title>Repeat</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest><item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/></manifest>
  <spine><itemref idref="ch1"/><itemref idref="ch1"/></spine>
</package>"#;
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
            repeated_opf,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    let mut reader = EpubReader::open(Cursor::new(z)).unwrap();
    assert_eq!(reader.package().spine.len(), 2);
    assert!(reader.read_spine_item(0).is_ok());
    assert!(reader.read_spine_item(1).is_ok());

    // Spine pointing ONLY at a non-XHTML file -> open fails with Damaged.
    let only_png_opf = br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:nonxhtml</dc:identifier>
    <dc:title>NonXhtml</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest><item id="p" href="p.png" media-type="image/png"/></manifest>
  <spine><itemref idref="p"/></spine>
</package>"#;
    let z2 = build_zip(&[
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
            only_png_opf,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/p.png", b"png", CompressionMethod::Stored),
    ]);
    assert!(matches!(
        open_package(Cursor::new(z2)),
        Err(EpubError::Damaged(_))
    ));

    // Mixed spine: index 0 valid XHTML, index 1 non-XHTML -> read_spine_item(1) returns Damaged.
    let mixed_opf = br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:mixed</dc:identifier>
    <dc:title>Mixed</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="js" href="evil.js" media-type="application/javascript"/>
  </manifest>
  <spine><itemref idref="ch1"/><itemref idref="js"/></spine>
</package>"#;
    let z3 = build_zip(&[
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
        ("OEBPS/content.opf", mixed_opf, CompressionMethod::Deflated),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ("OEBPS/evil.js", b"alert(1);", CompressionMethod::Stored),
    ]);
    let mut reader = EpubReader::open(Cursor::new(z3)).unwrap();
    assert!(matches!(
        reader.read_spine_item(1),
        Err(EpubError::Damaged(_))
    ));
}

#[test]
fn attack_ncx_and_nav_reject_dangerous_and_remote_urls() {
    let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:nav</dc:identifier>
    <dc:title>Nav</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx"><itemref idref="ch1"/></spine>
</package>"#;

    let nav = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
  <body>
    <nav epub:type="toc"><ol>
      <li><a href="javascript:alert(1)">JS</a></li>
      <li><a href="file:///etc/passwd">File</a></li>
      <li><a href="data:text/html,&lt;script&gt;">Data</a></li>
      <li><a href="https://evil.example/x">Remote</a></li>
      <li><a href="ch1.xhtml">Safe</a></li>
    </ol></nav>
    <nav epub:type="page-list"><ol>
      <li><a href="javascript:void(0)">1</a></li>
      <li><a href="ch1.xhtml">2</a></li>
    </ol></nav>
  </body>
</html>"#;

    let ncx = br#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <navMap>
    <navPoint id="n1" playOrder="1"><navLabel><text>JS</text></navLabel><content src="javascript:alert(1)"/></navPoint>
    <navPoint id="n2" playOrder="2"><navLabel><text>File</text></navLabel><content src="file:///etc/passwd"/></navPoint>
    <navPoint id="n3" playOrder="3"><navLabel><text>Data</text></navLabel><content src="data:text/plain,hi"/></navPoint>
    <navPoint id="n4" playOrder="4"><navLabel><text>Remote</text></navLabel><content src="http://evil.example/x"/></navPoint>
    <navPoint id="n5" playOrder="5"><navLabel><text>SafeNCX</text></navLabel><content src="ch1.xhtml"/></navPoint>
  </navMap>
</ncx>"#;

    let z_nav = build_zip(&[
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
        ("OEBPS/nav.xhtml", nav, CompressionMethod::Deflated),
        ("OEBPS/toc.ncx", ncx, CompressionMethod::Deflated),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    let pkg = open_package(Cursor::new(z_nav)).unwrap();
    assert_eq!(pkg.toc.len(), 1);
    assert_eq!(pkg.toc[0].label, "Safe");
    assert_eq!(pkg.page_list.len(), 1);
    assert_eq!(pkg.page_list[0].label, "2");

    // Also verify NCX fallback path directly by omitting nav.xhtml from the archive.
    let opf_ncx_only = br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="2.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:ncx</dc:identifier>
    <dc:title>NCX</dc:title>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine toc="ncx"><itemref idref="ch1"/></spine>
</package>"#;
    let z_ncx = build_zip(&[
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
            opf_ncx_only,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/toc.ncx", ncx, CompressionMethod::Deflated),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    let pkg_ncx = open_package(Cursor::new(z_ncx)).unwrap();
    assert_eq!(pkg_ncx.toc.len(), 1);
    assert_eq!(pkg_ncx.toc[0].label, "SafeNCX");
}

#[test]
fn attack_encrypted_entries_reject_every_drm_scheme() {
    let schemes = [
        "http://www.w3.org/2001/04/xmlenc#aes128-cbc",
        "http://www.w3.org/2001/04/xmlenc#aes256-cbc",
        "http://www.w3.org/2001/04/xmlenc#rsa-oaep-mgf1p",
        "http://readium.org/lcp/1.0/encryption",
        "http://www.apple.com/fairplay",
        "http://www.idpf.org/2008/embedding",
        "http://ns.adobe.com/pdf/enc#RC",
    ];
    for alg in schemes {
        let enc = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container" xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  <enc:EncryptedData>
    <enc:EncryptionMethod Algorithm="{alg}"/>
    <enc:CipherData><enc:CipherReference URI="OEBPS/ch1.xhtml"/></enc:CipherData>
  </enc:EncryptedData>
</encryption>"#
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
                "META-INF/encryption.xml",
                enc.as_bytes(),
                CompressionMethod::Deflated,
            ),
            (
                "OEBPS/content.opf",
                MINIMAL_OPF,
                CompressionMethod::Deflated,
            ),
            ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
        ]);
        assert!(
            matches!(
                open_package(Cursor::new(z)),
                Err(EpubError::DrmProtected(_))
            ),
            "expected DrmProtected for algorithm {alg}"
        );
    }

    // Adobe ADEPT rights.xml
    let rights = br#"<?xml version="1.0" encoding="UTF-8"?>
<adept:rights xmlns:adept="http://ns.adobe.com/adept">
  <adept:licenseToken/>
</adept:rights>"#;
    let z_adept = build_zip(&[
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
        ("META-INF/rights.xml", rights, CompressionMethod::Deflated),
        (
            "OEBPS/content.opf",
            MINIMAL_OPF,
            CompressionMethod::Deflated,
        ),
        ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Deflated),
    ]);
    assert!(matches!(
        open_package(Cursor::new(z_adept)),
        Err(EpubError::DrmProtected(_))
    ));
}

// ============================================================================
// 3. Bounded mutation pass (2,000 fixed-seed cases, < 30s, zero panics)
// ============================================================================

struct XorShift64(u64);

impl XorShift64 {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next() as usize) % bound
        }
    }
}

fn fixture_epub_nav_rich() -> Vec<u8> {
    let opf = br#"<?xml version="1.0" encoding="UTF-8"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:f1</dc:identifier>
    <dc:title>Fixture One</dc:title>
    <dc:creator>Author One</dc:creator>
    <dc:language>en</dc:language>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#;
    let nav = br#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
  <body><nav epub:type="toc"><ol><li><a href="ch1.xhtml">Ch 1</a></li></ol></nav></body>
</html>"#;
    let ch1 = br##"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml">
  <body>
    <h1 id="h1">Title</h1>
    <p>Hello <em>world</em> <a href="#fn1">1</a>.</p>
    <blockquote><p>Quote.</p></blockquote>
    <table><tr><th>A</th><td>1</td></tr></table>
    <aside id="fn1"><p>Footnote.</p></aside>
  </body>
</html>"##;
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
        ("OEBPS/content.opf", opf, CompressionMethod::Deflated),
        ("OEBPS/nav.xhtml", nav, CompressionMethod::Deflated),
        ("OEBPS/ch1.xhtml", ch1, CompressionMethod::Deflated),
    ])
}

#[test]
fn mutation_pass_2000_cases_never_panics() {
    let fixtures = [
        ("minimal", minimal_epub_bytes()),
        ("nav_rich", fixture_epub_nav_rich()),
        (
            "stored_minimal",
            build_zip(&[
                (
                    "mimetype",
                    b"application/epub+zip",
                    CompressionMethod::Stored,
                ),
                (
                    "META-INF/container.xml",
                    CONTAINER_XML,
                    CompressionMethod::Stored,
                ),
                ("OEBPS/content.opf", MINIMAL_OPF, CompressionMethod::Stored),
                ("OEBPS/ch1.xhtml", MINIMAL_CH1, CompressionMethod::Stored),
            ]),
        ),
    ];

    let mut rng = XorShift64(0xDEAD_BEEF_CAFE_BABEu64);
    let started = Instant::now();
    let total_cases = 2_000usize;

    for case in 0..total_cases {
        let (fname, base) = &fixtures[case % fixtures.len()];
        let mut buf = base.clone();
        let op = rng.next_usize(3);
        match op {
            0 => {
                // Flip 1..=8 random bytes.
                let flips = 1 + rng.next_usize(8);
                for _ in 0..flips {
                    if !buf.is_empty() {
                        let idx = rng.next_usize(buf.len());
                        buf[idx] ^= (1 + rng.next_usize(255)) as u8;
                    }
                }
            }
            1 => {
                // Truncate to a random prefix.
                let new_len = rng.next_usize(buf.len() + 1);
                buf.truncate(new_len);
            }
            _ => {
                // Splice a random slice into another offset.
                if buf.len() > 8 {
                    let src_start = rng.next_usize(buf.len() - 4);
                    let len = 1 + rng.next_usize((buf.len() - src_start).min(64));
                    let slice = buf[src_start..src_start + len].to_vec();
                    let dst = rng.next_usize(buf.len());
                    buf.splice(dst..dst, slice);
                }
            }
        }

        let res = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(mut reader) = EpubReader::open(Cursor::new(&buf)) {
                let count = reader.package().spine.len().min(8);
                for i in 0..count {
                    let _ = reader.read_spine_item(i);
                }
            }
        }));
        assert!(
            res.is_ok(),
            "panic on mutation case {case} (fixture={fname}, op={op}, len={})",
            buf.len()
        );
    }

    assert!(
        started.elapsed().as_secs_f64() < 30.0,
        "mutation pass exceeded 30s: {:?}",
        started.elapsed()
    );
}
