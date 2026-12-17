//! EPUB 2 & 3 package parsing: `META-INF/container.xml`, OPF metadata/manifest/spine,
//! DRM/encryption inspection (`META-INF/encryption.xml`, `META-INF/rights.xml`),
//! EPUB 3 navigation (`toc` and `page-list`), and EPUB 2 NCX fallback.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use quick_xml::events::Event;

use super::archive::{
    SafeArchive, normalize_archive_path, percent_decode_once, resolve_relative_href,
};
use super::limits::{
    EpubError, LimitKind, MAX_LINKS_AND_IDS, MAX_PACKAGE_FILE_BYTES, MAX_SPINE_ITEMS,
};
use super::xml::{
    BoundedXml, attr_local, attr_unqualified, decode_xml_bytes, local_name, resolve_general_ref,
    sanitize_label, unescape_text,
};

const CONTAINER_PATH: &str = "META-INF/container.xml";
const ENCRYPTION_PATH: &str = "META-INF/encryption.xml";
const RIGHTS_PATH: &str = "META-INF/rights.xml";
const OPF_MEDIA_TYPE: &str = "application/oebps-package+xml";
const NCX_MEDIA_TYPE: &str = "application/x-dtbncx+xml";

const IDPF_FONT_OBFUSCATION: &str = "http://www.idpf.org/2008/embedding";
const ADOBE_FONT_OBFUSCATION: &str = "http://ns.adobe.com/pdf/enc#RC";
const ADOBE_RIGHTS: &[u8] = b"http://ns.adobe.com/adept";
const XML_ENCRYPTION: &[u8] = b"http://www.w3.org/2001/04/xmlenc#";

/// EPUB specification version declared on the OPF `<package>` element.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EpubVersion {
    V2,
    V3,
    Other(String),
}

/// A creator (`dc:creator`) from OPF metadata, with optional role and sort name (`file-as`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Creator {
    pub name: String,
    pub role: Option<String>,
    pub file_as: Option<String>,
}

/// Core bibliographic metadata extracted from the OPF `<metadata>` element.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    pub titles: Vec<String>,
    pub creators: Vec<Creator>,
    pub languages: Vec<String>,
    pub date: Option<String>,
    pub publisher: Option<String>,
    pub identifiers: Vec<String>,
}

/// A single item declared in the OPF `<manifest>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestItem {
    pub id: String,
    pub href: String,
    /// Normalized path inside the EPUB archive (resolved relative to the OPF file).
    pub path: String,
    pub media_type: String,
    pub properties: Vec<String>,
}

/// A spine entry (`<itemref>`) referencing a manifest item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpineItem {
    pub idref: String,
    pub linear: bool,
    pub properties: Vec<String>,
}

/// A table-of-contents entry from the EPUB 3 navigation document or EPUB 2 NCX.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NavPoint {
    pub label: String,
    /// Resolved archive path (without fragment), if this entry links to a resource.
    pub path: Option<String>,
    /// Optional `#fragment` identifier.
    pub fragment: Option<String>,
    pub depth: usize,
}

/// A printed page target from EPUB 3 `page-list` or EPUB 2 NCX `pageList`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageTarget {
    pub label: String,
    /// Resolved archive path (without fragment).
    pub path: String,
    /// Optional `#fragment` identifier.
    pub fragment: Option<String>,
}

/// Parsed, safety-checked EPUB package ready for filing or reading.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub version: EpubVersion,
    pub opf_path: String,
    pub fixed_layout: bool,
    pub metadata: Metadata,
    pub manifest: Vec<ManifestItem>,
    pub spine: Vec<SpineItem>,
    pub(crate) spine_steps: Vec<(u32, u32)>,
    pub toc: Vec<NavPoint>,
    pub page_list: Vec<PageTarget>,
}

impl Package {
    /// Whether `spine[spine_index]` is fixed-layout, applying item-level overrides
    /// (`rendition:layout-pre-paginated` / `rendition:layout-reflowable`) over the
    /// package default.
    pub fn is_fixed_layout(&self, spine_index: usize) -> bool {
        if let Some(item) = self.spine.get(spine_index) {
            if item
                .properties
                .iter()
                .any(|p| p == "rendition:layout-pre-paginated")
            {
                return true;
            }
            if item
                .properties
                .iter()
                .any(|p| p == "rendition:layout-reflowable")
            {
                return false;
            }
        }
        self.fixed_layout
    }
}

/// Open and parse an EPUB package safely from a `Read + Seek` byte stream.
pub fn open_package<R: Read + Seek>(reader: R) -> Result<Package, EpubError> {
    open_package_with_archive(reader).map(|(_, pkg)| pkg)
}

pub(crate) fn open_package_with_archive<R: Read + Seek>(
    reader: R,
) -> Result<(SafeArchive<R>, Package), EpubError> {
    let mut archive = SafeArchive::open(reader)?;

    if !archive.contains(CONTAINER_PATH) {
        return Err(EpubError::Damaged(
            "missing `META-INF/container.xml`".into(),
        ));
    }
    let container_bytes = archive.read_bounded(CONTAINER_PATH, MAX_PACKAGE_FILE_BYTES)?;
    let container_xml = decode_xml_bytes(&container_bytes)?;
    let opf_path = parse_container(&container_xml)?;

    if !archive.contains(&opf_path) {
        return Err(EpubError::Damaged(format!(
            "OPF rootfile `{opf_path}` not found in archive"
        )));
    }
    let opf_bytes = archive.read_bounded(&opf_path, MAX_PACKAGE_FILE_BYTES)?;
    let opf_xml = decode_xml_bytes(&opf_bytes)?;
    let opf = parse_opf(&opf_path, &opf_xml)?;

    // Inspect rights and encryption metadata before loading any other resources.
    if archive.contains(RIGHTS_PATH) {
        let rights_bytes = archive.read_bounded(RIGHTS_PATH, MAX_PACKAGE_FILE_BYTES)?;
        let rights_xml = decode_xml_bytes(&rights_bytes)?;
        check_rights_xml(&rights_xml)?;
    }

    if archive.contains(ENCRYPTION_PATH) {
        let enc_bytes = archive.read_bounded(ENCRYPTION_PATH, MAX_PACKAGE_FILE_BYTES)?;
        let enc_xml = decode_xml_bytes(&enc_bytes)?;
        check_encryption_xml(&enc_xml, &opf.manifest)?;
    }

    let manifest_by_id: HashMap<_, _> = opf.manifest.iter().map(|item| (&item.id, item)).collect();
    if opf.spine.is_empty()
        || !opf.spine.iter().any(|item| {
            manifest_by_id.get(&item.idref).is_some_and(|entry| {
                matches!(
                    entry.media_type.as_str(),
                    "application/xhtml+xml" | "image/svg+xml"
                ) && archive.contains(&entry.path)
            })
        })
    {
        return Err(EpubError::Damaged(
            "EPUB has no readable spine entry".into(),
        ));
    }

    // Parse navigation (EPUB 3 nav preferred, falling back to EPUB 2 NCX).
    let (toc, page_list) = load_navigation(&mut archive, &opf)?;

    Ok((
        archive,
        Package {
            version: opf.version,
            opf_path,
            fixed_layout: opf.fixed_layout,
            metadata: opf.metadata,
            manifest: opf.manifest,
            spine: opf.spine,
            spine_steps: opf.spine_steps,
            toc,
            page_list,
        },
    ))
}

fn parse_container(xml: &str) -> Result<String, EpubError> {
    let mut parser = BoundedXml::new(xml);
    let mut first_rootfile = None;
    let mut in_rootfiles = false;
    let mut is_container = false;
    loop {
        match parser.next_event()? {
            Event::Start(e) if parser.depth() == 1 => {
                is_container = local_name(e.name().as_ref()) == b"container";
            }
            Event::Start(e) if parser.depth() == 2 => {
                in_rootfiles = is_container && local_name(e.name().as_ref()) == b"rootfiles";
            }
            Event::Start(e) | Event::Empty(e)
                if in_rootfiles
                    && parser.depth() >= 2
                    && local_name(e.name().as_ref()) == b"rootfile"
                    && first_rootfile.is_none() =>
            {
                if attr_unqualified(&e, b"media-type")?.as_deref() == Some(OPF_MEDIA_TYPE)
                    && let Some(full_path) = attr_unqualified(&e, b"full-path")?
                {
                    if full_path.contains('#') {
                        return Err(EpubError::Damaged(
                            "OPF rootfile path has a fragment".into(),
                        ));
                    }
                    first_rootfile = Some(normalize_archive_path(&percent_decode_once(
                        full_path.trim(),
                    )?)?);
                }
            }
            Event::End(_) if parser.depth() == 1 => in_rootfiles = false,
            Event::Eof => break,
            _ => {}
        }
    }
    first_rootfile
        .ok_or_else(|| EpubError::Damaged("`META-INF/container.xml` has no OPF rootfile".into()))
}

struct ParsedOpf {
    version: EpubVersion,
    fixed_layout: bool,
    metadata: Metadata,
    manifest: Vec<ManifestItem>,
    spine: Vec<SpineItem>,
    spine_steps: Vec<(u32, u32)>,
    spine_toc_id: Option<String>,
}

struct PendingCreator {
    id: Option<String>,
    name: String,
    role: Option<String>,
    file_as: Option<String>,
}

fn parse_opf(opf_path: &str, xml: &str) -> Result<ParsedOpf, EpubError> {
    let mut parser = BoundedXml::new(xml);
    let mut version = None;
    let mut fixed_layout = false;
    let mut metadata = Metadata::default();
    let mut pending_creators: Vec<PendingCreator> = Vec::new();
    let mut refinements: HashMap<String, Vec<(String, String)>> = HashMap::new();
    let mut manifest = Vec::new();
    let mut manifest_ids = HashSet::new();
    let mut manifest_paths = HashSet::new();
    let mut spine = Vec::new();
    let mut spine_steps = Vec::new();
    let mut package_children = 0;
    let mut spine_step = 0;
    let mut spine_children = 0;
    let mut spine_toc_id = None;

    let mut in_metadata = false;
    let mut in_manifest = false;
    let mut in_spine = false;

    // Active metadata element being accumulated.
    enum MetaCapture {
        Title,
        Creator {
            id: Option<String>,
            role: Option<String>,
            file_as: Option<String>,
        },
        Language,
        Date,
        Publisher,
        Identifier,
        MetaRefinement {
            refines_id: String,
            property: String,
        },
        RenditionLayout,
    }
    let mut active_meta: Option<(MetaCapture, String)> = None;

    loop {
        match parser.next_event()? {
            Event::Start(e) => {
                if parser.depth() == 2 {
                    package_children += 1;
                } else if in_spine && parser.depth() == 3 {
                    spine_children += 1;
                }
                let qname = e.name();
                let name = local_name(qname.as_ref());
                match name {
                    b"package" if parser.depth() == 1 => {
                        let raw = attr_local(&e, b"version")?.unwrap_or_default();
                        version = Some(parse_epub_version(raw.trim()));
                    }
                    b"metadata" if parser.depth() == 2 => in_metadata = true,
                    b"manifest" if parser.depth() == 2 => in_manifest = true,
                    b"spine" if parser.depth() == 2 => {
                        in_spine = true;
                        spine_step = 2 * package_children;
                        spine_children = 0;
                        spine_toc_id = attr_local(&e, b"toc")?;
                    }
                    _ if in_metadata && parser.depth() == 3 => match name {
                        b"title" => active_meta = Some((MetaCapture::Title, String::new())),
                        b"creator" => {
                            let id = attr_local(&e, b"id")?;
                            let role = attr_local(&e, b"role")?;
                            let file_as = attr_local(&e, b"file-as")?;
                            active_meta =
                                Some((MetaCapture::Creator { id, role, file_as }, String::new()));
                        }
                        b"language" => active_meta = Some((MetaCapture::Language, String::new())),
                        b"date" => active_meta = Some((MetaCapture::Date, String::new())),
                        b"publisher" => {
                            active_meta = Some((MetaCapture::Publisher, String::new()));
                        }
                        b"identifier" => {
                            active_meta = Some((MetaCapture::Identifier, String::new()));
                        }
                        b"meta" => {
                            let property = attr_local(&e, b"property")?;
                            let refines = attr_local(&e, b"refines")?;
                            if let (Some(refines), Some(property)) = (refines, property.clone())
                                && let Some(target_id) = refines.trim().strip_prefix('#')
                            {
                                active_meta = Some((
                                    MetaCapture::MetaRefinement {
                                        refines_id: target_id.to_owned(),
                                        property: property.trim().to_owned(),
                                    },
                                    String::new(),
                                ));
                            } else if property.as_deref().map(str::trim) == Some("rendition:layout")
                            {
                                active_meta = Some((MetaCapture::RenditionLayout, String::new()));
                            }
                        }
                        _ => {}
                    },
                    b"item" if in_manifest && parser.depth() == 3 => {
                        if let Some(item) = parse_manifest_item(opf_path, &e, &mut manifest_ids)? {
                            manifest.push(item);
                        }
                    }
                    b"itemref" if in_spine && parser.depth() == 3 => {
                        push_spine_item(&mut spine, &e)?;
                        spine_steps.push((spine_step, 2 * spine_children));
                    }
                    _ => {}
                }
            }
            Event::Empty(e) => {
                if parser.depth() == 1 {
                    package_children += 1;
                } else if in_spine && parser.depth() == 2 {
                    spine_children += 1;
                }
                let qname = e.name();
                let name = local_name(qname.as_ref());
                match name {
                    b"item" if in_manifest && parser.depth() == 2 => {
                        if let Some(item) = parse_manifest_item(opf_path, &e, &mut manifest_ids)? {
                            manifest.push(item);
                        }
                    }
                    b"itemref" if in_spine && parser.depth() == 2 => {
                        push_spine_item(&mut spine, &e)?;
                        spine_steps.push((spine_step, 2 * spine_children));
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if let Some((_, ref mut buf)) = active_meta {
                    let raw = std::str::from_utf8(t.as_ref())
                        .map_err(|_| EpubError::Damaged("non-UTF-8 XML text".into()))?;
                    buf.push_str(&unescape_text(raw)?);
                }
            }
            Event::GeneralRef(r) => {
                if let Some((_, ref mut buf)) = active_meta {
                    buf.push_str(&resolve_general_ref(&r)?);
                }
            }
            Event::CData(c) => {
                if let Some((_, ref mut buf)) = active_meta {
                    let raw = std::str::from_utf8(c.as_ref())
                        .map_err(|_| EpubError::Damaged("non-UTF-8 XML CDATA".into()))?;
                    buf.push_str(raw);
                }
            }
            Event::End(e) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                match name {
                    b"metadata" if parser.depth() == 1 => {
                        in_metadata = false;
                        active_meta = None;
                    }
                    b"manifest" if parser.depth() == 1 => in_manifest = false,
                    b"spine" if parser.depth() == 1 => in_spine = false,
                    _ if in_metadata && parser.depth() == 2 => {
                        if let Some((capture, text)) = active_meta.take() {
                            let val = sanitize_label(&text);
                            if !val.is_empty() {
                                match capture {
                                    MetaCapture::Title => metadata.titles.push(val),
                                    MetaCapture::Creator { id, role, file_as } => {
                                        pending_creators.push(PendingCreator {
                                            id,
                                            name: val,
                                            role: role
                                                .map(|r| sanitize_label(&r))
                                                .filter(|s| !s.is_empty()),
                                            file_as: file_as
                                                .map(|f| sanitize_label(&f))
                                                .filter(|s| !s.is_empty()),
                                        });
                                    }
                                    MetaCapture::Language => metadata.languages.push(val),
                                    MetaCapture::Date => {
                                        if metadata.date.is_none() {
                                            metadata.date = Some(val);
                                        }
                                    }
                                    MetaCapture::Publisher => {
                                        if metadata.publisher.is_none() {
                                            metadata.publisher = Some(val);
                                        }
                                    }
                                    MetaCapture::Identifier => metadata.identifiers.push(val),
                                    MetaCapture::MetaRefinement {
                                        refines_id,
                                        property,
                                    } => {
                                        refinements
                                            .entry(refines_id)
                                            .or_default()
                                            .push((property, val));
                                    }
                                    MetaCapture::RenditionLayout => {
                                        fixed_layout = val.eq_ignore_ascii_case("pre-paginated");
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    let Some(version) = version else {
        return Err(EpubError::Damaged(
            "OPF document is missing `<package>` root element".into(),
        ));
    };
    if matches!(version, EpubVersion::Other(_)) {
        return Err(EpubError::Damaged(
            "WrOS needs an EPUB 2 or 3 publication".into(),
        ));
    }
    for item in &manifest {
        if !manifest_paths.insert(&item.path) {
            return Err(EpubError::Damaged("duplicate EPUB manifest item".into()));
        }
    }

    // Apply EPUB 3 `<meta refines="#id">` refinements to creators.
    for mut creator in pending_creators {
        if let Some(id) = &creator.id
            && let Some(props) = refinements.remove(id)
        {
            for (prop, val) in props {
                match prop.as_str() {
                    "role" if creator.role.is_none() => creator.role = Some(val),
                    "file-as" if creator.file_as.is_none() => creator.file_as = Some(val),
                    _ => {}
                }
            }
        }
        metadata.creators.push(Creator {
            name: creator.name,
            role: creator.role,
            file_as: creator.file_as,
        });
    }

    Ok(ParsedOpf {
        version,
        fixed_layout,
        metadata,
        manifest,
        spine,
        spine_steps,
        spine_toc_id,
    })
}

fn parse_epub_version(raw: &str) -> EpubVersion {
    if raw.starts_with("3.") || raw == "3" {
        EpubVersion::V3
    } else if raw.starts_with("2.") || raw == "2" {
        EpubVersion::V2
    } else {
        EpubVersion::Other(raw.to_owned())
    }
}

fn parse_manifest_item(
    opf_path: &str,
    e: &quick_xml::events::BytesStart<'_>,
    ids: &mut HashSet<String>,
) -> Result<Option<ManifestItem>, EpubError> {
    let id = attr_local(e, b"id")?
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| EpubError::Damaged("manifest item has no identifier".into()))?;
    if !ids.insert(id.clone()) {
        return Err(EpubError::Damaged("duplicate EPUB manifest item".into()));
    }
    let href = attr_local(e, b"href")?
        .ok_or_else(|| EpubError::Damaged("manifest item has no path".into()))?;
    let media_type = attr_local(e, b"media-type")?
        .filter(|media| !media.trim().is_empty())
        .ok_or_else(|| EpubError::Damaged("manifest item has no media type".into()))?;
    let remote = href.trim();
    if is_font_media_type(&media_type)
        && (remote.starts_with("//")
            || remote.split_once("://").is_some_and(|(scheme, _)| {
                scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
            }))
    {
        return Ok(None);
    }
    let properties = attr_local(e, b"properties")?
        .map(|p| p.split_whitespace().map(str::to_owned).collect())
        .unwrap_or_default();
    let (path, fragment) = resolve_relative_href(opf_path, &href)?;
    if fragment.is_some() {
        return Err(EpubError::Damaged(
            "manifest item points to a fragment".into(),
        ));
    }
    Ok(Some(ManifestItem {
        id,
        href,
        path,
        media_type,
        properties,
    }))
}

fn push_spine_item(
    spine: &mut Vec<SpineItem>,
    e: &quick_xml::events::BytesStart<'_>,
) -> Result<(), EpubError> {
    if spine.len() >= MAX_SPINE_ITEMS {
        return Err(EpubError::LimitExceeded(LimitKind::SpineItems));
    }
    let idref = attr_local(e, b"idref")?
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| EpubError::Damaged("spine item has no identifier".into()))?;
    let linear = attr_local(e, b"linear")?
        .map(|v| !v.eq_ignore_ascii_case("no"))
        .unwrap_or(true);
    let properties = attr_local(e, b"properties")?
        .map(|p| p.split_whitespace().map(str::to_owned).collect())
        .unwrap_or_default();
    spine.push(SpineItem {
        idref,
        linear,
        properties,
    });
    Ok(())
}

/// A rights notice alone is permitted. An Adobe ADEPT license is a DRM signal.
fn check_rights_xml(xml: &str) -> Result<(), EpubError> {
    let mut parser = BoundedXml::new(xml);
    loop {
        match parser.next_event()? {
            Event::Start(e) | Event::Empty(e)
                if matches!(
                    local_name(e.name().as_ref()),
                    b"rights" | b"licenseToken" | b"encryptedKey"
                ) && parser.namespace_is(e.name(), ADOBE_RIGHTS) =>
            {
                return Err(EpubError::DrmProtected(
                    "Adobe ADEPT rights metadata".into(),
                ));
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

#[derive(Default)]
struct EncryptionEntry {
    algorithm: Option<String>,
    uri: Option<String>,
    have_cipher: bool,
    in_cipher: bool,
}

/// Allow only the XML Encryption shape used for a local obfuscated font.
fn check_encryption_xml(xml: &str, manifest: &[ManifestItem]) -> Result<(), EpubError> {
    let manifest_by_path: HashMap<&str, &ManifestItem> =
        manifest.iter().map(|m| (m.path.as_str(), m)).collect();
    let unsupported = || EpubError::DrmProtected("unsupported EPUB encryption declaration".into());

    let mut parser = BoundedXml::new(xml);
    let mut current = None;
    loop {
        let event = parser.next_event()?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => {
                let depth = parser.depth() + usize::from(empty);
                let name = e.name();
                let local = local_name(name.as_ref());
                if depth == 1 && local == b"encryption" {
                    continue;
                }
                if !parser.namespace_is(name, XML_ENCRYPTION) {
                    return Err(unsupported());
                }
                if depth == 2 && local == b"EncryptedData" && !empty && current.is_none() {
                    current = Some(EncryptionEntry::default());
                    continue;
                }
                let entry = current.as_mut().ok_or_else(unsupported)?;
                match (depth, local) {
                    (3, b"EncryptionMethod") if entry.algorithm.is_none() => {
                        entry.algorithm =
                            Some(attr_local(&e, b"Algorithm")?.ok_or_else(unsupported)?);
                    }
                    (3, b"CipherData") if !entry.have_cipher && !empty => {
                        entry.have_cipher = true;
                        entry.in_cipher = true;
                    }
                    (4, b"CipherReference") if entry.in_cipher && entry.uri.is_none() => {
                        entry.uri = Some(attr_local(&e, b"URI")?.ok_or_else(unsupported)?);
                    }
                    _ => return Err(unsupported()),
                }
            }
            Event::End(e)
                if parser.depth() == 2 && local_name(e.name().as_ref()) == b"CipherData" =>
            {
                current.as_mut().ok_or_else(unsupported)?.in_cipher = false;
            }
            Event::End(e)
                if parser.depth() == 1 && local_name(e.name().as_ref()) == b"EncryptedData" =>
            {
                let entry = current.take().ok_or_else(unsupported)?;
                let algorithm = entry.algorithm.ok_or_else(unsupported)?;
                let uri = entry.uri.ok_or_else(unsupported)?;
                validate_encrypted_entry(&algorithm, &uri, &manifest_by_path)?;
            }
            Event::Text(t) if t.iter().all(u8::is_ascii_whitespace) => {}
            Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => return Err(unsupported()),
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

fn validate_encrypted_entry(
    algorithm: &str,
    uri: &str,
    manifest_by_path: &HashMap<&str, &ManifestItem>,
) -> Result<(), EpubError> {
    let is_font_obfuscation =
        algorithm == IDPF_FONT_OBFUSCATION || algorithm == ADOBE_FONT_OBFUSCATION;
    if !is_font_obfuscation {
        return Err(EpubError::DrmProtected(format!(
            "unsupported encryption algorithm `{algorithm}` on `{uri}`"
        )));
    }
    let (resolved, fragment) = resolve_relative_href("", uri)
        .map_err(|_| EpubError::DrmProtected("unsafe encrypted resource reference".into()))?;
    if fragment.is_some() {
        return Err(EpubError::DrmProtected(
            "encrypted resource points to a fragment".into(),
        ));
    }
    let Some(item) = manifest_by_path.get(resolved.as_str()) else {
        return Err(EpubError::DrmProtected(format!(
            "font obfuscation targets undeclared resource `{resolved}`"
        )));
    };
    if !is_font_media_type(&item.media_type) {
        return Err(EpubError::DrmProtected(format!(
            "font obfuscation on non-font resource `{resolved}` (`{}`)",
            item.media_type
        )));
    }
    Ok(())
}

fn is_font_media_type(media_type: &str) -> bool {
    let lower = media_type.trim().to_ascii_lowercase();
    lower.starts_with("font/")
        || lower.starts_with("application/font-")
        || lower.starts_with("application/x-font-")
        || lower == "application/vnd.ms-opentype"
}

fn load_navigation<R: Read + Seek>(
    archive: &mut SafeArchive<R>,
    opf: &ParsedOpf,
) -> Result<(Vec<NavPoint>, Vec<PageTarget>), EpubError> {
    let (mut toc, mut page_list) = (Vec::new(), Vec::new());
    // 1. Prefer EPUB 3 navigation document (`properties="nav"`).
    if let Some(nav_item) = opf
        .manifest
        .iter()
        .find(|item| item.properties.iter().any(|p| p == "nav"))
        && archive.contains(&nav_item.path)
    {
        (toc, page_list) = usable_navigation(archive, &nav_item.path, parse_epub3_nav_raw)?;
        if !toc.is_empty() && !page_list.is_empty() {
            return Ok((toc, page_list));
        }
    }

    // 2. Fallback to EPUB 2 NCX (`spine toc="..."` or `application/x-dtbncx+xml`).
    let ncx_item = opf
        .spine_toc_id
        .as_deref()
        .and_then(|toc_id| opf.manifest.iter().find(|item| item.id == toc_id))
        .or_else(|| {
            opf.manifest
                .iter()
                .find(|item| item.media_type.eq_ignore_ascii_case(NCX_MEDIA_TYPE))
        });
    if let Some(ncx) = ncx_item
        && archive.contains(&ncx.path)
    {
        let (ncx_toc, ncx_pages) = usable_navigation(archive, &ncx.path, parse_ncx_raw)?;
        if toc.is_empty() {
            toc = ncx_toc;
        }
        if page_list.is_empty() {
            page_list = ncx_pages;
        }
    }

    if toc.len() + page_list.len() > MAX_LINKS_AND_IDS {
        return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
    }
    Ok((toc, page_list))
}

type Navigation = (Vec<NavPoint>, Vec<PageTarget>);
type RawNavigation = (Vec<RawTocItem>, Vec<PageTarget>);

enum RawTocItem {
    Point(NavPoint),
    /// Subtree boundary for an unresolved or unlabelled TOC entry so earlier
    /// siblings at the same depth cannot adopt its valid descendants.
    Boundary(usize),
}

impl RawTocItem {
    fn depth(&self) -> usize {
        match self {
            Self::Point(point) => point.depth,
            Self::Boundary(depth) => *depth,
        }
    }
}

fn usable_navigation<R: Read + Seek>(
    archive: &mut SafeArchive<R>,
    path: &str,
    parse: fn(&str, &str) -> Result<RawNavigation, EpubError>,
) -> Result<Navigation, EpubError> {
    let navigation = archive
        .read_bounded(path, MAX_PACKAGE_FILE_BYTES)
        .and_then(|bytes| decode_xml_bytes(&bytes))
        .and_then(|xml| parse(path, &xml));
    let (raw_toc, mut pages) = match navigation {
        Ok(navigation) => navigation,
        Err(EpubError::Damaged(_)) => return Ok(Navigation::default()),
        Err(error) => return Err(error),
    };
    let mut kept = vec![false; raw_toc.len()];
    let mut kept_depths: Vec<usize> = Vec::new();
    for (idx, item) in raw_toc.iter().enumerate().rev() {
        let depth = item.depth();
        let mut has_descendant = false;
        while kept_depths.last().is_some_and(|&d| d > depth) {
            kept_depths.pop();
            has_descendant = true;
        }
        match item {
            RawTocItem::Point(point) => {
                if let Some(target) = point.path.as_deref() {
                    if archive.contains(target) {
                        kept[idx] = true;
                        kept_depths.push(depth);
                    } else if has_descendant {
                        // Keep a subtree boundary at `depth` so an earlier sibling
                        // cannot adopt descendants of this discarded entry, while a
                        // true ancestor at a shallower depth still sees them.
                        kept_depths.push(depth);
                    }
                } else if has_descendant {
                    kept[idx] = true;
                    kept_depths.push(depth);
                }
            }
            RawTocItem::Boundary(_) => {
                if has_descendant {
                    kept_depths.push(depth);
                }
            }
        }
    }
    let toc = raw_toc
        .into_iter()
        .zip(kept)
        .filter_map(|(item, keep)| match (item, keep) {
            (RawTocItem::Point(point), true) => Some(point),
            _ => None,
        })
        .collect();
    pages.retain(|page| archive.contains(&page.path));
    Ok((toc, pages))
}

fn nav_target(path: &str, href: &str) -> Result<Option<(String, Option<String>)>, EpubError> {
    match resolve_relative_href(path, href) {
        Ok(target) => Ok(Some(target)),
        Err(EpubError::Damaged(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavKind {
    Toc,
    PageList,
}

#[cfg(test)]
fn parse_epub3_nav(
    nav_path: &str,
    xml: &str,
) -> Result<(Vec<NavPoint>, Vec<PageTarget>), EpubError> {
    let (raw, pages) = parse_epub3_nav_raw(nav_path, xml)?;
    let toc = raw
        .into_iter()
        .filter_map(|item| match item {
            RawTocItem::Point(point) => Some(point),
            RawTocItem::Boundary(_) => None,
        })
        .collect();
    Ok((toc, pages))
}

fn parse_epub3_nav_raw(nav_path: &str, xml: &str) -> Result<RawNavigation, EpubError> {
    let mut parser = BoundedXml::new(xml);
    let mut toc = Vec::new();
    let mut page_list = Vec::new();

    let mut active_nav: Option<(NavKind, usize)> = None;
    let mut xml_depth = 0usize;
    let mut ol_depth = 0usize;
    let mut active_link: Option<(Option<String>, String)> = None;
    let mut active_span: Option<(usize, String)> = None;

    loop {
        match parser.next_event()? {
            Event::Start(e) => {
                xml_depth += 1;
                let qname = e.name();
                let name = local_name(qname.as_ref());
                if name == b"nav" && active_nav.is_none() {
                    if let Some(epub_type) = attr_local(&e, b"type")? {
                        let kind = epub_type.split_whitespace().find_map(|tok| match tok {
                            "toc" => Some(NavKind::Toc),
                            "page-list" => Some(NavKind::PageList),
                            _ => None,
                        });
                        if let Some(kind) = kind {
                            active_nav = Some((kind, xml_depth));
                            ol_depth = 0;
                        }
                    }
                } else if active_nav.is_some() {
                    if name == b"ol" {
                        ol_depth += 1;
                    } else if name == b"a" && active_link.is_none() {
                        let href = attr_local(&e, b"href")?;
                        active_link = Some((href, String::new()));
                    } else if name == b"span"
                        && active_nav.is_some_and(|(kind, _)| kind == NavKind::Toc)
                        && active_link.is_none()
                        && active_span.is_none()
                        && ol_depth > 0
                    {
                        active_span = Some((xml_depth, String::new()));
                    }
                }
            }
            Event::Text(t) => {
                if let Some((_, ref mut label)) = active_link {
                    let raw = std::str::from_utf8(t.as_ref())
                        .map_err(|_| EpubError::Damaged("non-UTF-8 nav text".into()))?;
                    label.push_str(&unescape_text(raw)?);
                } else if let Some((_, ref mut label)) = active_span {
                    let raw = std::str::from_utf8(t.as_ref())
                        .map_err(|_| EpubError::Damaged("non-UTF-8 nav text".into()))?;
                    label.push_str(&unescape_text(raw)?);
                }
            }
            Event::GeneralRef(r) => {
                if let Some((_, ref mut label)) = active_link {
                    label.push_str(&resolve_general_ref(&r)?);
                } else if let Some((_, ref mut label)) = active_span {
                    label.push_str(&resolve_general_ref(&r)?);
                }
            }
            Event::CData(data) => {
                if let Some((_, ref mut label)) = active_link {
                    label.push_str(
                        std::str::from_utf8(data.as_ref())
                            .map_err(|_| EpubError::Damaged("non-UTF-8 nav text".into()))?,
                    );
                } else if let Some((_, ref mut label)) = active_span {
                    label.push_str(
                        std::str::from_utf8(data.as_ref())
                            .map_err(|_| EpubError::Damaged("non-UTF-8 nav text".into()))?,
                    );
                }
            }
            Event::End(e) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                if let Some((kind, nav_depth)) = active_nav {
                    if name == b"a"
                        && let Some((href, raw_label)) = active_link.take()
                    {
                        let label = sanitize_label(&raw_label);
                        let depth = ol_depth.saturating_sub(1);
                        if !label.is_empty() {
                            if toc.len() + page_list.len() >= MAX_LINKS_AND_IDS {
                                return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
                            }
                            let resolved = match href.as_deref() {
                                Some(h) if !h.trim().is_empty() => nav_target(nav_path, h)?,
                                _ => None,
                            };
                            match kind {
                                NavKind::Toc => {
                                    if let Some((path, fragment)) = resolved {
                                        toc.push(RawTocItem::Point(NavPoint {
                                            label,
                                            path: Some(path),
                                            fragment,
                                            depth,
                                        }));
                                    } else {
                                        toc.push(RawTocItem::Boundary(depth));
                                    }
                                }
                                NavKind::PageList => {
                                    if let Some((path, fragment)) = resolved {
                                        page_list.push(PageTarget {
                                            label,
                                            path,
                                            fragment,
                                        });
                                    }
                                }
                            }
                        } else if kind == NavKind::Toc {
                            if toc.len() + page_list.len() >= MAX_LINKS_AND_IDS {
                                return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
                            }
                            toc.push(RawTocItem::Boundary(depth));
                        }
                    } else if name == b"span"
                        && active_span
                            .as_ref()
                            .is_some_and(|(depth, _)| *depth == xml_depth)
                    {
                        if let Some((_, raw_label)) = active_span.take() {
                            let label = sanitize_label(&raw_label);
                            let depth = ol_depth.saturating_sub(1);
                            if toc.len() + page_list.len() >= MAX_LINKS_AND_IDS {
                                return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
                            }
                            if !label.is_empty() {
                                toc.push(RawTocItem::Point(NavPoint {
                                    label,
                                    path: None,
                                    fragment: None,
                                    depth,
                                }));
                            } else {
                                toc.push(RawTocItem::Boundary(depth));
                            }
                        }
                    } else if name == b"ol" {
                        ol_depth = ol_depth.saturating_sub(1);
                    } else if name == b"nav" && xml_depth == nav_depth {
                        active_nav = None;
                    }
                }
                xml_depth = xml_depth.saturating_sub(1);
            }
            Event::Empty(e) => {
                if active_nav.is_some_and(|(kind, _)| kind == NavKind::Toc)
                    && ol_depth > 0
                    && active_link.is_none()
                    && active_span.is_none()
                    && matches!(local_name(e.name().as_ref()), b"span" | b"a")
                {
                    if toc.len() + page_list.len() >= MAX_LINKS_AND_IDS {
                        return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
                    }
                    toc.push(RawTocItem::Boundary(ol_depth.saturating_sub(1)));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    Ok((toc, page_list))
}

fn parse_ncx_raw(ncx_path: &str, xml: &str) -> Result<RawNavigation, EpubError> {
    let mut parser = BoundedXml::new(xml);
    let mut toc = Vec::new();
    let mut page_list = Vec::new();

    let mut in_nav_map = false;
    let mut in_page_list = false;
    let mut nav_point_depth = 0usize;
    let mut in_text = false;
    let mut text_buf = String::new();

    // Stack of open navPoints: (label, path, fragment, depth, emitted).
    struct OpenPoint {
        label: String,
        path: Option<String>,
        fragment: Option<String>,
        depth: usize,
        emitted: bool,
        has_content: bool,
    }
    let mut point_stack: Vec<OpenPoint> = Vec::new();
    let mut page_target: Option<(String, Option<String>, Option<String>)> = None;

    loop {
        match parser.next_event()? {
            Event::Start(e) => match local_name(e.name().as_ref()) {
                b"navMap" => in_nav_map = true,
                b"pageList" => in_page_list = true,
                b"navPoint" if in_nav_map => {
                    // Emit parent before descending into child so TOC order is pre-order.
                    if let Some(parent) = point_stack.last_mut()
                        && !parent.emitted
                    {
                        if toc.len() + page_list.len() >= MAX_LINKS_AND_IDS {
                            return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
                        }
                        if parent.label.is_empty() || (parent.has_content && parent.path.is_none())
                        {
                            toc.push(RawTocItem::Boundary(parent.depth));
                        } else {
                            toc.push(RawTocItem::Point(NavPoint {
                                label: parent.label.clone(),
                                path: parent.path.clone(),
                                fragment: parent.fragment.clone(),
                                depth: parent.depth,
                            }));
                        }
                        parent.emitted = true;
                    }
                    point_stack.push(OpenPoint {
                        label: String::new(),
                        path: None,
                        fragment: None,
                        depth: nav_point_depth,
                        emitted: false,
                        has_content: false,
                    });
                    nav_point_depth += 1;
                }
                b"pageTarget" if in_page_list => {
                    page_target = Some((String::new(), None, None));
                }
                b"text" if in_nav_map || in_page_list => {
                    in_text = true;
                    text_buf.clear();
                }
                b"content" if in_nav_map || in_page_list => {
                    if page_target.is_none()
                        && let Some(top) = point_stack.last_mut()
                    {
                        top.has_content = true;
                    }
                    if let Some(src) = attr_local(&e, b"src")?
                        && let Some((p, f)) = nav_target(ncx_path, &src)?
                    {
                        if let Some(pt) = page_target.as_mut() {
                            pt.1 = Some(p);
                            pt.2 = f;
                        } else if let Some(top) = point_stack.last_mut() {
                            top.path = Some(p);
                            top.fragment = f;
                        }
                    }
                }
                _ => {}
            },
            Event::Empty(e) => {
                if local_name(e.name().as_ref()) == b"content" && (in_nav_map || in_page_list) {
                    if page_target.is_none()
                        && let Some(top) = point_stack.last_mut()
                    {
                        top.has_content = true;
                    }
                    if let Some(src) = attr_local(&e, b"src")?
                        && let Some((p, f)) = nav_target(ncx_path, &src)?
                    {
                        if let Some(pt) = page_target.as_mut() {
                            pt.1 = Some(p);
                            pt.2 = f;
                        } else if let Some(top) = point_stack.last_mut() {
                            top.path = Some(p);
                            top.fragment = f;
                        }
                    }
                }
            }
            Event::Text(t) if in_text => {
                let raw = std::str::from_utf8(t.as_ref())
                    .map_err(|_| EpubError::Damaged("non-UTF-8 NCX text".into()))?;
                text_buf.push_str(&unescape_text(raw)?);
            }
            Event::GeneralRef(r) if in_text => {
                text_buf.push_str(&resolve_general_ref(&r)?);
            }
            Event::CData(data) if in_text => {
                text_buf.push_str(
                    std::str::from_utf8(data.as_ref())
                        .map_err(|_| EpubError::Damaged("non-UTF-8 NCX text".into()))?,
                );
            }
            Event::End(e) => match local_name(e.name().as_ref()) {
                b"navMap" => in_nav_map = false,
                b"pageList" => in_page_list = false,
                b"text" if in_text => {
                    in_text = false;
                    let label = sanitize_label(&text_buf);
                    if let Some(pt) = page_target.as_mut() {
                        if pt.0.is_empty() {
                            pt.0 = label;
                        }
                    } else if let Some(top) = point_stack.last_mut()
                        && top.label.is_empty()
                    {
                        top.label = label;
                    }
                }
                b"navPoint" if in_nav_map => {
                    nav_point_depth = nav_point_depth.saturating_sub(1);
                    if let Some(point) = point_stack.pop()
                        && !point.emitted
                        && !point.label.is_empty()
                        && !(point.has_content && point.path.is_none())
                    {
                        if toc.len() + page_list.len() >= MAX_LINKS_AND_IDS {
                            return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
                        }
                        toc.push(RawTocItem::Point(NavPoint {
                            label: point.label,
                            path: point.path,
                            fragment: point.fragment,
                            depth: point.depth,
                        }));
                    }
                }
                b"pageTarget" if in_page_list => {
                    if let Some((label, Some(path), fragment)) = page_target.take()
                        && !label.is_empty()
                    {
                        if toc.len() + page_list.len() >= MAX_LINKS_AND_IDS {
                            return Err(EpubError::LimitExceeded(LimitKind::LinksAndIds));
                        }
                        page_list.push(PageTarget {
                            label,
                            path,
                            fragment,
                        });
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }

    Ok((toc, page_list))
}

#[cfg(test)]
mod rc36_package_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn rc36_cr214_026_rights_xml_large_inherited_xmlns_is_linear() {
        let mut xml = String::from(r#"<root xmlns="https://example.com/"#);
        for _ in 0..4_000 {
            xml.push_str("a&amp;");
        }
        xml.push_str(r#"">"#);
        for _ in 0..8_000 {
            xml.push_str("<x/>");
        }
        xml.push_str("</root>");
        let started = Instant::now();
        check_rights_xml(&xml).expect("benign rights xml should pass");
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "check_rights_xml took {:?} on repeated inherited xmlns",
            started.elapsed()
        );
    }

    #[test]
    fn rc36_cr214_024_epub3_nav_retains_span_group_headings() {
        let nav_xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li>
        <span>Part I</span>
        <ol>
          <li><a href="ch1.xhtml">Chapter 1</a></li>
        </ol>
      </li>
    </ol>
  </nav>
</body>
</html>"#;
        let (toc, _pages) = parse_epub3_nav("OEBPS/nav.xhtml", nav_xhtml).expect("valid nav");
        assert_eq!(
            toc.len(),
            2,
            "expected Part I heading + Chapter 1, got {toc:?}"
        );
        assert_eq!(toc[0].label, "Part I");
        assert_eq!(toc[0].path, None);
        assert_eq!(toc[0].depth, 0);
        assert_eq!(toc[1].label, "Chapter 1");
        assert_eq!(toc[1].path.as_deref(), Some("OEBPS/ch1.xhtml"));
        assert_eq!(toc[1].depth, 1);
    }

    #[test]
    fn cr259_4955345430_discarded_linked_nav_does_not_leak_descendants_to_sibling() {
        use std::io::Cursor;
        let nav_xhtml = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li><span>Empty Sibling</span></li>
      <li>
        <a href="missing.xhtml">Missing Parent</a>
        <ol>
          <li><a href="real.xhtml">Real Child</a></li>
        </ol>
      </li>
    </ol>
  </nav>
</body>
</html>"#;
        // Build a minimal ZIP archive containing nav.xhtml and real.xhtml (not missing.xhtml).
        let mut buf = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zip.start_file("mimetype", opts).unwrap();
            std::io::Write::write_all(&mut zip, b"application/epub+zip").unwrap();
            zip.start_file("OEBPS/nav.xhtml", opts).unwrap();
            std::io::Write::write_all(&mut zip, nav_xhtml.as_bytes()).unwrap();
            zip.start_file("OEBPS/real.xhtml", opts).unwrap();
            std::io::Write::write_all(&mut zip, b"<html/>").unwrap();
            zip.finish().unwrap();
        }
        let mut archive = SafeArchive::open(Cursor::new(buf)).expect("valid archive");
        let (toc, _) = usable_navigation(&mut archive, "OEBPS/nav.xhtml", parse_epub3_nav_raw)
            .expect("usable navigation");
        let labels: Vec<&str> = toc.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["Real Child"],
            "empty sibling must not adopt descendants of a discarded linked entry: {toc:?}"
        );
    }

    #[test]
    fn cr259_4957682844_unresolved_href_preserves_subtree_boundary() {
        use std::io::Cursor;
        for bad_anchor in [
            r#"<a href="https://example.com/outside">External Parent</a>"#,
            r#"<a href="">Blank Parent</a>"#,
            r#"<a>Missing Href Parent</a>"#,
        ] {
            let nav_xhtml = format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li><span>Empty Sibling</span></li>
      <li>
        {bad_anchor}
        <ol>
          <li><a href="real.xhtml">Real Child</a></li>
        </ol>
      </li>
    </ol>
  </nav>
</body>
</html>"#
            );
            let mut buf = Vec::new();
            {
                let mut zip = zip::ZipWriter::new(Cursor::new(&mut buf));
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
                zip.start_file("mimetype", opts).unwrap();
                std::io::Write::write_all(&mut zip, b"application/epub+zip").unwrap();
                zip.start_file("OEBPS/nav.xhtml", opts).unwrap();
                std::io::Write::write_all(&mut zip, nav_xhtml.as_bytes()).unwrap();
                zip.start_file("OEBPS/real.xhtml", opts).unwrap();
                std::io::Write::write_all(&mut zip, b"<html/>").unwrap();
                zip.finish().unwrap();
            }
            let mut archive = SafeArchive::open(Cursor::new(buf)).expect("valid archive");
            let (toc, _) = usable_navigation(&mut archive, "OEBPS/nav.xhtml", parse_epub3_nav_raw)
                .expect("usable navigation");
            let labels: Vec<&str> = toc.iter().map(|p| p.label.as_str()).collect();
            assert_eq!(
                labels,
                vec!["Real Child"],
                "empty sibling must not adopt descendants of unresolved anchor {bad_anchor}: {toc:?}"
            );
        }
    }

    #[test]
    fn cr259_4961675002_empty_and_self_closing_span_labels_preserve_boundary() {
        use std::io::Cursor;
        for empty_label in ["<span> </span>", "<span></span>", "<span/>", "<a/>"] {
            let nav_xhtml = format!(
                r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li><span>Empty Sibling</span></li>
      <li>
        {empty_label}
        <ol>
          <li><a href="real.xhtml">Real Child</a></li>
        </ol>
      </li>
    </ol>
  </nav>
</body>
</html>"#
            );
            let mut buf = Vec::new();
            {
                let mut zip = zip::ZipWriter::new(Cursor::new(&mut buf));
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
                zip.start_file("mimetype", opts).unwrap();
                std::io::Write::write_all(&mut zip, b"application/epub+zip").unwrap();
                zip.start_file("OEBPS/nav.xhtml", opts).unwrap();
                std::io::Write::write_all(&mut zip, nav_xhtml.as_bytes()).unwrap();
                zip.start_file("OEBPS/real.xhtml", opts).unwrap();
                std::io::Write::write_all(&mut zip, b"<html/>").unwrap();
                zip.finish().unwrap();
            }
            let mut archive = SafeArchive::open(Cursor::new(buf)).expect("valid archive");
            let (toc, _) = usable_navigation(&mut archive, "OEBPS/nav.xhtml", parse_epub3_nav_raw)
                .expect("usable navigation");
            let labels: Vec<&str> = toc.iter().map(|p| p.label.as_str()).collect();
            assert_eq!(
                labels,
                vec!["Real Child"],
                "empty sibling must not adopt descendants of {empty_label}: {toc:?}"
            );
        }

        // Enclosing nonempty heading with a real descendant is still preserved.
        let nav_with_ancestor = r#"<?xml version="1.0" encoding="utf-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
      <li>
        <span>Part I</span>
        <ol>
          <li><span>Empty Sibling</span></li>
          <li>
            <span> </span>
            <ol>
              <li><a href="real.xhtml">Real Child</a></li>
            </ol>
          </li>
        </ol>
      </li>
    </ol>
  </nav>
</body>
</html>"#;
        let mut buf = Vec::new();
        {
            let mut zip = zip::ZipWriter::new(Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zip.start_file("mimetype", opts).unwrap();
            std::io::Write::write_all(&mut zip, b"application/epub+zip").unwrap();
            zip.start_file("OEBPS/nav.xhtml", opts).unwrap();
            std::io::Write::write_all(&mut zip, nav_with_ancestor.as_bytes()).unwrap();
            zip.start_file("OEBPS/real.xhtml", opts).unwrap();
            std::io::Write::write_all(&mut zip, b"<html/>").unwrap();
            zip.finish().unwrap();
        }
        let mut archive = SafeArchive::open(Cursor::new(buf)).expect("valid archive");
        let (toc, _) = usable_navigation(&mut archive, "OEBPS/nav.xhtml", parse_epub3_nav_raw)
            .expect("usable navigation");
        let labels: Vec<&str> = toc.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["Part I", "Real Child"],
            "nonempty ancestor heading must be preserved while empty sibling is dropped: {toc:?}"
        );
    }
}
