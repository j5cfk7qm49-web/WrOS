//! Bounded XML pull-parsing over `quick-xml` for EPUB package documents.
//!
//! Enforces event count, nesting depth, and attribute count limits on every event
//! before building any domain structures. Supports UTF-8 (with optional BOM) and
//! BOM-marked UTF-16. Rejects DOCTYPE internal subsets and entity declarations.

use std::borrow::Cow;

use std::collections::HashMap;

use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::name::{QName, ResolveResult};
use quick_xml::{NsReader, Reader};

use super::limits::{EpubError, LimitKind, MAX_XML_ATTRIBUTES, MAX_XML_DEPTH, MAX_XML_EVENTS};
use super::xhtml_entities::resolve_xhtml_entity;

/// Decode UTF-8 (optional BOM) or BOM-marked UTF-16 (LE/BE) to a UTF-8 string.
pub(crate) fn decode_xml_bytes(bytes: &[u8]) -> Result<String, EpubError> {
    let (xml, encoding): (String, &[u8]) = if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        (decode_utf16(rest, true)?, b"UTF-16LE")
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        (decode_utf16(rest, false)?, b"UTF-16BE")
    } else {
        let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        (
            std::str::from_utf8(bytes)
                .map_err(|_| EpubError::Damaged("invalid UTF-8 XML".into()))?
                .to_owned(),
            b"UTF-8",
        )
    };
    if let Ok(Event::Decl(decl)) = Reader::from_str(&xml).read_event()
        && let Some(declared) = decl.encoding()
    {
        let declared =
            declared.map_err(|_| EpubError::Damaged("invalid XML encoding declaration".into()))?;
        if !(declared.eq_ignore_ascii_case(encoding)
            || (encoding != b"UTF-8" && declared.eq_ignore_ascii_case(b"UTF-16")))
        {
            return Err(EpubError::Damaged(
                "unsupported or inconsistent XML encoding".into(),
            ));
        }
    }
    Ok(xml)
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> Result<String, EpubError> {
    if !bytes.len().is_multiple_of(2) {
        return Err(EpubError::Damaged("odd byte length in UTF-16 XML".into()));
    }
    let units = bytes.as_chunks::<2>().0.iter().map(|c| {
        if little_endian {
            u16::from_le_bytes([c[0], c[1]])
        } else {
            u16::from_be_bytes([c[0], c[1]])
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| EpubError::Damaged("invalid UTF-16 surrogate in XML".into()))
}

/// Stateful pull-parser guard that enforces XML event, depth, and attribute limits.
pub(crate) struct BoundedXml<'a> {
    reader: NsReader<&'a [u8]>,
    events: usize,
    depth: usize,
    root_seen: bool,
    doctype_seen: bool,
    allow_xhtml_entities: bool,
    namespace_cache: HashMap<Box<[u8]>, Option<Box<[u8]>>>,
}

impl<'a> BoundedXml<'a> {
    pub(crate) fn new(xml: &'a str) -> Self {
        Self::with_entity_mode(xml, false)
    }

    pub(crate) fn new_chapter(xml: &'a str) -> Self {
        Self::with_entity_mode(xml, true)
    }

    fn with_entity_mode(xml: &'a str, allow_xhtml_entities: bool) -> Self {
        let mut reader = NsReader::from_str(xml);
        reader.config_mut().trim_text(false);
        reader.config_mut().check_end_names = true;
        Self {
            reader,
            events: 0,
            depth: 0,
            root_seen: false,
            doctype_seen: false,
            allow_xhtml_entities,
            namespace_cache: HashMap::new(),
        }
    }

    pub(crate) fn depth(&self) -> usize {
        self.depth
    }

    pub(crate) fn namespace_is(&mut self, name: QName<'_>, namespace: &[u8]) -> bool {
        let ResolveResult::Bound(raw) = self.reader.resolver().resolve_element(name).0 else {
            return false;
        };
        let raw_bytes = raw.as_ref();
        if !raw_bytes.contains(&b'&') {
            return raw_bytes == namespace;
        }
        if let Some(cached) = self.namespace_cache.get(raw_bytes) {
            return cached.as_deref() == Some(namespace);
        }
        let decoded = std::str::from_utf8(raw_bytes)
            .ok()
            .and_then(|value| unescape_text(value).ok())
            .map(|value| value.into_owned().into_bytes().into_boxed_slice());
        let matched = decoded.as_deref() == Some(namespace);
        self.namespace_cache.insert(raw_bytes.into(), decoded);
        matched
    }

    pub(crate) fn next_event(&mut self) -> Result<Event<'a>, EpubError> {
        let event = self
            .reader
            .read_event()
            .map_err(|e| EpubError::Damaged(format!("malformed XML: {e}")))?;

        self.events += 1;
        if self.events > MAX_XML_EVENTS {
            return Err(EpubError::LimitExceeded(LimitKind::XmlEvents));
        }

        match &event {
            Event::Start(e) => {
                self.check_root()?;
                self.depth += 1;
                if self.depth > MAX_XML_DEPTH {
                    return Err(EpubError::LimitExceeded(LimitKind::XmlDepth));
                }
                check_attribute_count(e, self.allow_xhtml_entities)?;
            }
            Event::Empty(e) => {
                self.check_root()?;
                if self.depth + 1 > MAX_XML_DEPTH {
                    return Err(EpubError::LimitExceeded(LimitKind::XmlDepth));
                }
                check_attribute_count(e, self.allow_xhtml_entities)?;
            }
            Event::End(_) => {
                self.depth = self.depth.saturating_sub(1);
            }
            Event::DocType(dt) => {
                if self.root_seen || self.doctype_seen {
                    return Err(EpubError::Damaged("unexpected XML DOCTYPE".into()));
                }
                self.doctype_seen = true;
                // Allow inert EPUB 2 DOCTYPE (e.g. NCX), reject internal subsets / entities.
                let raw: &[u8] = dt.as_ref();
                if raw.contains(&b'[') || contains_ascii_ci(raw, b"<!entity") {
                    return Err(EpubError::Damaged(
                        "XML DOCTYPE internal subsets and entity declarations are not allowed"
                            .into(),
                    ));
                }
            }
            Event::Decl(_) if self.events != 1 => {
                return Err(EpubError::Damaged("unexpected XML declaration".into()));
            }
            Event::Text(t) if self.depth == 0 && !t.iter().all(u8::is_ascii_whitespace) => {
                return Err(EpubError::Damaged("text outside the XML root".into()));
            }
            Event::CData(_) | Event::GeneralRef(_) if self.depth == 0 => {
                return Err(EpubError::Damaged("text outside the XML root".into()));
            }
            Event::GeneralRef(r) => {
                if self.allow_xhtml_entities {
                    resolve_chapter_general_ref(r)?;
                } else {
                    resolve_general_ref(r)?;
                }
            }
            Event::Eof if !self.root_seen || self.depth != 0 => {
                return Err(EpubError::Damaged("incomplete XML document".into()));
            }
            _ => {}
        }

        Ok(event)
    }

    fn check_root(&mut self) -> Result<(), EpubError> {
        if self.depth == 0 {
            if self.root_seen {
                return Err(EpubError::Damaged("multiple XML root elements".into()));
            }
            self.root_seen = true;
        }
        Ok(())
    }
}

fn check_attribute_count(e: &BytesStart<'_>, allow_xhtml_entities: bool) -> Result<(), EpubError> {
    let mut count = 0usize;
    for attr in e.attributes() {
        let attr =
            attr.map_err(|err| EpubError::Damaged(format!("malformed XML attribute: {err}")))?;
        count += 1;
        if count > MAX_XML_ATTRIBUTES {
            return Err(EpubError::LimitExceeded(LimitKind::XmlAttributes));
        }
        if attr.value.contains(&b'&') {
            let res = if allow_xhtml_entities {
                attr.normalized_value_with(
                    quick_xml::XmlVersion::Implicit1_0,
                    1,
                    resolve_xhtml_entity,
                )
            } else {
                attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
            };
            res.map_err(|_| EpubError::Damaged("invalid XML attribute entity".into()))?;
        }
    }
    Ok(())
}

fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}

/// Extract the local name (stripping any XML namespace prefix like `dc:` or `opf:`).
pub(crate) fn local_name(raw: &[u8]) -> &[u8] {
    match raw.iter().rposition(|&b| b == b':') {
        Some(pos) => &raw[pos + 1..],
        None => raw,
    }
}

/// Read an attribute by its local name (matching with or without namespace prefix)
/// and unescape predefined/numeric XML references.
pub(crate) fn attr_local(e: &BytesStart<'_>, target: &[u8]) -> Result<Option<String>, EpubError> {
    attr_matching(
        e,
        |name| !name.starts_with(b"xmlns:") && local_name(name) == target,
        false,
    )
}

/// Read a chapter attribute by its local name and unescape predefined XML,
/// numeric, and fixed XHTML 1.0 named character references.
pub(crate) fn attr_local_chapter(
    e: &BytesStart<'_>,
    target: &[u8],
) -> Result<Option<String>, EpubError> {
    attr_matching(
        e,
        |name| !name.starts_with(b"xmlns:") && local_name(name) == target,
        true,
    )
}

pub(crate) fn attr_unqualified(
    e: &BytesStart<'_>,
    target: &[u8],
) -> Result<Option<String>, EpubError> {
    attr_matching(e, |name| name == target, false)
}

fn attr_matching(
    e: &BytesStart<'_>,
    matches: impl Fn(&[u8]) -> bool,
    allow_xhtml_entities: bool,
) -> Result<Option<String>, EpubError> {
    for attr in e.attributes() {
        let attr =
            attr.map_err(|err| EpubError::Damaged(format!("malformed XML attribute: {err}")))?;
        if matches(attr.key.as_ref()) {
            let val = if allow_xhtml_entities {
                attr.normalized_value_with(
                    quick_xml::XmlVersion::Implicit1_0,
                    1,
                    resolve_xhtml_entity,
                )
            } else {
                attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
            }
            .map_err(|err| EpubError::Damaged(format!("invalid XML attribute entity: {err}")))?;
            return Ok(Some(val.into_owned()));
        }
    }
    Ok(None)
}

/// Unescape text content using predefined XML entities and numeric character references.
pub(crate) fn unescape_text<'a>(raw: &'a str) -> Result<Cow<'a, str>, EpubError> {
    quick_xml::escape::unescape(raw)
        .map_err(|e| EpubError::Damaged(format!("unsupported or malformed XML entity: {e}")))
}

/// Unescape XHTML chapter text using numeric references and the fixed XHTML 1.0 entity table.
pub(crate) fn unescape_chapter_text<'a>(raw: &'a str) -> Result<Cow<'a, str>, EpubError> {
    quick_xml::escape::unescape_with(raw, resolve_xhtml_entity)
        .map_err(|e| EpubError::Damaged(format!("unsupported or malformed XML entity: {e}")))
}

/// Resolve a `quick-xml` `Event::GeneralRef` (predefined XML entity or numeric character reference).
pub(crate) fn resolve_general_ref(r: &BytesRef<'_>) -> Result<String, EpubError> {
    resolve_general_ref_with(r, quick_xml::escape::resolve_predefined_entity)
}

/// Resolve a `quick-xml` `Event::GeneralRef` in an XHTML chapter using numeric
/// references and the fixed XHTML 1.0 entity table.
pub(crate) fn resolve_chapter_general_ref(r: &BytesRef<'_>) -> Result<String, EpubError> {
    resolve_general_ref_with(r, resolve_xhtml_entity)
}

fn resolve_general_ref_with(
    r: &BytesRef<'_>,
    resolve_named: impl Fn(&str) -> Option<&'static str>,
) -> Result<String, EpubError> {
    if let Some(ch) = r
        .resolve_char_ref()
        .map_err(|e| EpubError::Damaged(format!("malformed XML character reference: {e}")))?
    {
        return Ok(ch.to_string());
    }
    let name = std::str::from_utf8(r.as_ref())
        .map_err(|_| EpubError::Damaged("non-UTF-8 XML entity reference".into()))?;
    if let Some(resolved) = resolve_named(name) {
        return Ok(resolved.to_owned());
    }
    Err(EpubError::Damaged(format!(
        "unsupported XML entity reference `&{name};`"
    )))
}

/// Strip terminal control characters and bidi overrides from untrusted text labels.
pub fn sanitize_label(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.chars() {
        if (ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
            || matches!(
                ch,
                '\u{061C}'
                    | '\u{200E}'
                    | '\u{200F}'
                    | '\u{202A}'..='\u{202E}'
                    | '\u{2066}'..='\u{206F}'
            )
        {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_chapter_text_resolves_inline_xhtml_entities_while_strict_rejects() {
        assert_eq!(
            unescape_chapter_text("Caf&eacute;&nbsp;&mdash;&hellip;&copy;").unwrap(),
            "Caf\u{00E9}\u{00A0}\u{2014}\u{2026}\u{00A9}"
        );
        assert_eq!(
            unescape_chapter_text("a&amp;nbsp;b &#x2014; &#160;").unwrap(),
            "a&nbsp;b \u{2014} \u{00A0}"
        );
        assert!(matches!(
            unescape_chapter_text("bad &notarealname; ref"),
            Err(EpubError::Damaged(_))
        ));
        assert!(matches!(
            unescape_text("Caf&eacute;"),
            Err(EpubError::Damaged(_))
        ));
        assert!(matches!(
            unescape_text("a&nbsp;b"),
            Err(EpubError::Damaged(_))
        ));
    }

    #[test]
    fn chapter_attributes_keep_markup_characters_from_entities() {
        let tag = BytesStart::from_content(r#"img alt="Tom &amp; Jerry &lt;b&gt;&nbsp;x""#, 3);
        check_attribute_count(&tag, true).unwrap();
        assert_eq!(
            attr_local_chapter(&tag, b"alt").unwrap().as_deref(),
            Some("Tom & Jerry <b>\u{00A0}x")
        );
        assert!(matches!(
            check_attribute_count(&tag, false),
            Err(EpubError::Damaged(_))
        ));
        assert!(matches!(
            attr_local(&tag, b"alt"),
            Err(EpubError::Damaged(_))
        ));
    }
}
