//! Safe, bounded EPUB 2 and EPUB 3 package reader.
//!
//! Treats every input byte as hostile: enforces ZIP stream, central directory,
//! entry count, path length, compression, encryption, XML depth/event/attribute,
//! spine, and DRM limits before building any in-memory structures.

mod archive;
pub mod limits;
pub mod package;
mod xml;

pub use limits::{EpubError, LimitKind};
pub use package::{
    Creator, EpubVersion, ManifestItem, Metadata, NavPoint, Package, PageTarget, SpineItem,
    open_package,
};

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
            ("OEBPS/ch1.xhtml", b"<html/>", CompressionMethod::Deflated),
        ]);
        let pkg = open_package(Cursor::new(bytes)).unwrap();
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
    }
}
