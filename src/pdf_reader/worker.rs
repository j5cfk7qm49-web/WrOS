use std::ffi::c_void;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::mem::ManuallyDrop;
use std::os::fd::FromRawFd;
use std::os::unix::fs::FileExt;
use std::path::Path;

use pdfium_render::prelude::*;

use super::protocol::*;
use super::sandbox;

pub fn run() -> io::Result<()> {
    // SAFETY: the host attaches the read-only PDF and private duplex stream to fd 0 and 1.
    // _exit owns cleanup; std File's destructor may inspect flags under debug Rust.
    let file = ManuallyDrop::new(unsafe { File::from_raw_fd(0) });
    let mut pipe = ManuallyDrop::new(unsafe { File::from_raw_fd(1) });
    let [version, parent] = read_words(&mut *pipe)?;
    if version != VERSION {
        return Err(io::ErrorKind::InvalidData.into());
    }
    sandbox::limit(parent)?;
    let len = match file_len(&file) {
        Ok(len) => len,
        Err(error) => return send(&mut pipe, OPEN, Err(error)),
    };
    let Some(library) = option_env!("WROS_PDFIUM_LIB").filter(|p| Path::new(p).is_absolute())
    else {
        return send(&mut pipe, OPEN, Err(Failure::Unavailable));
    };
    // Load the pinned ELF and its dependencies before turning off filesystem access.
    let Ok(bindings) = Pdfium::bind_to_library(Path::new(library)) else {
        return send(&mut pipe, OPEN, Err(Failure::Unavailable));
    };
    sandbox::confine()?;
    let pdfium = Pdfium::new(bindings);
    let source = Source {
        file: &file,
        len,
        position: 0,
    };
    let mut access = FileAccess {
        len: len as libc::c_ulong,
        get_block,
        source: std::ptr::from_ref(&source).cast(),
    };
    let b = pdfium.bindings();
    // SAFETY: FileAccess matches FPDF_FILEACCESS. Both access and its source live until closing
    // the document. PDFium never receives a pathname or an interactive form environment.
    let doc = unsafe { b.FPDF_LoadCustomDocument(std::ptr::from_mut(&mut access).cast(), None) };
    if doc.is_null() {
        let error = if unsafe { b.FPDF_GetLastError() } == 4 {
            Failure::Password // FPDF_ERR_PASSWORD
        } else {
            Failure::InvalidFile
        };
        return send(&mut pipe, OPEN, Err(error));
    }
    let result = serve(&pdfium, doc.cast(), source, &mut pipe);
    // SAFETY: the handle was opened above and serve has closed all of its pages.
    unsafe { b.FPDF_CloseDocument(doc) };
    result
}

#[derive(Clone, Copy)]
struct Source<'a> {
    file: &'a File,
    len: u64,
    position: u64,
}

impl Read for Source<'_> {
    fn read(&mut self, dest: &mut [u8]) -> io::Result<usize> {
        let max = dest
            .len()
            .min(self.len.saturating_sub(self.position) as usize);
        let count = self.file.read_at(&mut dest[..max], self.position)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl Seek for Source<'_> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let position = match from {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::End(offset) => self.len.checked_add_signed(offset),
            SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
        }
        .filter(|p| *p <= self.len)
        .ok_or(io::ErrorKind::InvalidInput)?;
        self.position = position;
        Ok(position)
    }
}

#[repr(C)]
struct FileAccess {
    len: libc::c_ulong,
    get_block: unsafe extern "C" fn(*const c_void, libc::c_ulong, *mut u8, libc::c_ulong) -> i32,
    source: *const c_void,
}

unsafe extern "C" fn get_block(
    source: *const c_void,
    offset: libc::c_ulong,
    dest: *mut u8,
    len: libc::c_ulong,
) -> i32 {
    // SAFETY: PDFium passes back the live callback context from FileAccess.
    let source = unsafe { &*source.cast::<Source<'_>>() };
    if dest.is_null() || offset > source.len || len > source.len - offset {
        return 0;
    }
    // SAFETY: PDFium provides a writable buffer of len bytes, limited above to the input size.
    let dest = unsafe { std::slice::from_raw_parts_mut(dest, len as usize) };
    i32::from(source.file.read_exact_at(dest, offset).is_ok())
}

fn serve(pdfium: &Pdfium, doc: *mut c_void, source: Source<'_>, pipe: &mut File) -> io::Result<()> {
    let b = pdfium.bindings();
    let count = unsafe { b.FPDF_GetPageCount(doc.cast()) };
    if count <= 0 || count as u32 > MAX_PAGES {
        return send(pipe, OPEN, Err(Failure::Limit));
    }
    send(pipe, OPEN, Ok(count.to_le_bytes().to_vec()))?;
    let mut text_doc = None;
    loop {
        let request = match read_words(pipe) {
            Ok(words) => Request::from_words(words)?,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        };
        let [_, op, index, ..] = request.words();
        let reply = if matches!(request, Request::Metadata) {
            document_metadata(b, doc, source, count as u32)
        } else if index >= count as u32 {
            Err(Failure::InvalidPage)
        } else {
            let page = unsafe { b.FPDF_LoadPage(doc.cast(), index as i32) };
            if page.is_null() {
                Err(Failure::InvalidPage)
            } else {
                let result = match request {
                    Request::Page(_) => page_facts(b, doc, page.cast(), index),
                    Request::Tile(_, tile) => render(b, page.cast(), tile),
                    Request::Text(_) => {
                        // The safe character API opens the same descriptor lazily.
                        let crop = crop_box(b, page.cast());
                        match (
                            crop,
                            text_doc
                                .get_or_insert_with(|| pdfium.load_pdf_from_reader(source, None)),
                        ) {
                            (Some(crop), Ok(text_doc)) => text(text_doc, index, crop),
                            (None, _) => Err(Failure::InvalidPage),
                            (_, Err(_)) => Err(Failure::Text),
                        }
                    }
                    Request::PageHasText(_) => {
                        page_has_text_reply(crop_box(b, page.cast()), |crop| {
                            page_has_visible_text(b, page.cast(), crop)
                        })
                    }
                    Request::Metadata => unreachable!(),
                };
                unsafe { b.FPDF_ClosePage(page) };
                result
            }
        };
        send(pipe, op, reply)?;
    }
}

fn send(pipe: &mut File, op: u32, reply: Result<Vec<u8>, Failure>) -> io::Result<()> {
    match reply {
        Ok(data) => {
            write_words(pipe, &[VERSION, op, 0, data.len() as u32])?;
            pipe.write_all(&data)
        }
        Err(error) => write_words(pipe, &[VERSION, op, error as u32, 0]),
    }
}

#[repr(C)]
struct PdfRect {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

fn crop_box(b: &dyn PdfiumLibraryBindings, page: *mut c_void) -> Option<Rect> {
    let mut rect = PdfRect {
        left: 0.0,
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
    };
    // PDFium intersects the media and crop boxes here and keeps PDF coordinates unrotated.
    let ok =
        unsafe { b.FPDF_GetPageBoundingBox(page.cast(), std::ptr::from_mut(&mut rect).cast()) };
    let crop = Rect {
        left: rect.left,
        bottom: rect.bottom,
        right: rect.right,
        top: rect.top,
    };
    (ok != 0 && crop.has_area()).then_some(crop)
}

fn page_facts(
    b: &dyn PdfiumLibraryBindings,
    doc: *mut c_void,
    page: *mut c_void,
    index: u32,
) -> Result<Vec<u8>, Failure> {
    let crop = crop_box(b, page).ok_or(Failure::InvalidPage)?;
    let (rotation, width, height) = unsafe {
        (
            b.FPDFPage_GetRotation(page.cast()),
            b.FPDF_GetPageWidthF(page.cast()),
            b.FPDF_GetPageHeightF(page.cast()),
        )
    };
    if !valid_dimension(width) || !valid_dimension(height) || !(0..=3).contains(&rotation) {
        return Err(Failure::InvalidPage);
    }
    let label_len =
        unsafe { b.FPDF_GetPageLabel(doc.cast(), index as i32, std::ptr::null_mut(), 0) };
    if label_len as usize > MAX_LABEL_BYTES || label_len % 2 != 0 {
        return Err(Failure::Limit);
    }
    let mut label = String::new();
    if label_len > 0 {
        let mut units = vec![0u16; label_len as usize / 2];
        let written = unsafe {
            b.FPDF_GetPageLabel(
                doc.cast(),
                index as i32,
                units.as_mut_ptr().cast(),
                label_len,
            )
        };
        if written != label_len || units.pop() != Some(0) {
            return Err(Failure::InvalidPage);
        }
        label = String::from_utf16_lossy(&units);
        label.retain(|c| !is_forbidden_metadata_char(c));
        if label.len() > MAX_LABEL_BYTES {
            return Err(Failure::Limit);
        }
    }
    let mut data = Vec::new();
    write_words(&mut data, &crop.words()).map_err(|_| Failure::Limit)?;
    write_words(
        &mut data,
        &[
            width.to_bits(),
            height.to_bits(),
            rotation as u32,
            page_content(b, page),
        ],
    )
    .map_err(|_| Failure::Limit)?;
    data.extend_from_slice(label.as_bytes());
    Ok(data)
}

fn page_content(b: &dyn PdfiumLibraryBindings, page: *mut c_void) -> u32 {
    // Only report evidence from top-level objects. A form or annotation can
    // draw content of its own, so its presence rules out calling the page blank.
    const IMAGE: i32 = 3; // FPDF_PAGEOBJ_IMAGE
    let count = unsafe { b.FPDFPage_CountObjects(page.cast()) };
    let annotations = unsafe { b.FPDFPage_GetAnnotCount(page.cast()) };
    let mut flags = if count < 0 || annotations != 0 {
        PAGE_OTHER_CONTENT
    } else {
        0
    };
    for index in 0..count {
        let object = unsafe { b.FPDFPage_GetObject(page.cast(), index) };
        flags |= if !object.is_null() && unsafe { b.FPDFPageObj_GetType(object) } == IMAGE {
            PAGE_IMAGES
        } else {
            PAGE_OTHER_CONTENT
        };
        if flags == PAGE_IMAGES | PAGE_OTHER_CONTENT {
            break;
        }
    }
    flags
}

fn text(doc: &PdfDocument<'_>, index: u32, crop: Rect) -> Result<Vec<u8>, Failure> {
    let page = doc
        .pages()
        .get(index as i32)
        .map_err(|_| Failure::InvalidPage)?;
    let text = page.text().map_err(|_| Failure::Text)?;
    let chars = text.chars();
    if chars.len() > MAX_CHARS {
        return Err(Failure::Limit);
    }
    let mut data = Vec::new();
    data.try_reserve_exact(chars.len() * GLYPH_BYTES)
        .map_err(|_| Failure::Limit)?;
    for (offset, glyph) in chars.iter().enumerate() {
        let generated = glyph.is_generated().unwrap_or(false);
        let Some(value) = glyph
            .unicode_char()
            .filter(|c| retained_char(*c, generated))
        else {
            continue;
        };
        let bounds = glyph
            .loose_bounds()
            .ok()
            .map(|rect| Rect {
                left: rect.left().value,
                bottom: rect.bottom().value,
                right: rect.right().value,
                top: rect.top().value,
            })
            .filter(|rect| rect.valid());
        if bounds.is_some_and(|rect| !rect.intersects(crop)) {
            continue;
        }
        if bounds.is_none() && !generated && value != '\u{2}' {
            continue;
        }
        let flags = (u32::from(generated) * GENERATED) | (u32::from(bounds.is_some()) * HAS_BOUNDS);
        write_words(&mut data, &[offset as u32, value as u32, flags])
            .map_err(|_| Failure::Limit)?;
        write_words(&mut data, &bounds.map_or([0; 4], Rect::words)).map_err(|_| Failure::Limit)?;
    }
    Ok(data)
}

fn render(
    b: &dyn PdfiumLibraryBindings,
    page: *mut c_void,
    tile: Tile,
) -> Result<Vec<u8>, Failure> {
    let size = tile.byte_len().ok_or(Failure::Limit)?;
    crop_box(b, page).ok_or(Failure::InvalidPage)?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(size).map_err(|_| Failure::Limit)?;
    pixels.resize(size, 0);
    // SAFETY: the external buffer's length is exactly stride * height and stays live until
    // FPDFBitmap_Destroy. RenderPageBitmap applies the PDF's own crop and rotation. Its
    // negative origin moves the viewport without allocating a bitmap for the whole page.
    unsafe {
        let bitmap = b.FPDFBitmap_CreateEx(
            tile.width as i32,
            tile.height as i32,
            4, // FPDFBitmap_BGRA
            pixels.as_mut_ptr().cast(),
            (tile.width * 4) as i32,
        );
        if bitmap.is_null() {
            return Err(Failure::Render);
        }
        b.FPDFBitmap_FillRect(
            bitmap,
            0,
            0,
            tile.width as i32,
            tile.height as i32,
            0xffff_ffff,
        );
        b.FPDF_RenderPageBitmap(
            bitmap,
            page.cast(),
            -(tile.x as i32),
            -(tile.y as i32),
            tile.page_width as i32,
            tile.page_height as i32,
            0,
            1, // FPDF_ANNOT
        );
        b.FPDFBitmap_Destroy(bitmap);
    }
    Ok(pixels)
}

fn document_metadata(
    b: &dyn PdfiumLibraryBindings,
    doc: *mut c_void,
    source: Source<'_>,
    page_count: u32,
) -> Result<Vec<u8>, Failure> {
    let (title, _) = meta_text(b, doc, "Title");
    let (author, _) = meta_text(b, doc, "Author");
    let (subject, info_subject_shortened) = meta_text(b, doc, "Subject");
    let (keywords, info_keywords_shortened) = meta_text(b, doc, "Keywords");
    let (creator, _) = meta_text(b, doc, "Creator");
    let (producer, _) = meta_text(b, doc, "Producer");
    let (creation_date, _) = meta_text(b, doc, "CreationDate");
    let (mod_date, _) = meta_text(b, doc, "ModDate");
    let info = InfoMetadata {
        title,
        author,
        subject,
        keywords,
        creator,
        producer,
        creation_date,
        mod_date,
    };
    let (xmp, mut shortened) = read_xmp(source);
    shortened.info_subject |= info_subject_shortened;
    shortened.info_keywords |= info_keywords_shortened;
    shortened.reply |= shortened.info_subject
        || shortened.info_keywords
        || shortened.xmp_doi
        || shortened.xmp_isbn
        || shortened.xmp_identifiers;
    let image_only = is_image_only(b, doc, page_count);
    let meta = DocumentMetadata {
        info,
        xmp,
        image_only,
        shortened,
    };
    encode_metadata(meta)
}

fn truncate_utf8_in_place(value: &mut String, max_bytes: usize) -> (bool, bool) {
    let shortened = value.len() > max_bytes;
    if shortened {
        let mut end = max_bytes;
        while end > 0 && !value.is_char_boundary(end) {
            end -= 1;
        }
        value.truncate(end);
    }
    while value.ends_with(' ') {
        value.pop();
    }
    (!value.is_empty(), shortened)
}

fn shrink_opt(field: &mut Option<String>, max_bytes: usize) -> bool {
    let Some(value) = field.as_mut() else {
        return false;
    };
    let (non_empty, shortened) = truncate_utf8_in_place(value, max_bytes);
    if !non_empty {
        *field = None;
    }
    shortened
}

fn shrink_vec(items: &mut Vec<String>, max_items: usize, max_bytes: usize) -> bool {
    items.truncate(max_items);
    let mut any_shortened = false;
    items.retain_mut(|item| {
        let (non_empty, shortened) = truncate_utf8_in_place(item, max_bytes);
        any_shortened |= shortened;
        non_empty
    });
    any_shortened
}

fn drop_overlong_vec(items: &mut Vec<String>, max_items: usize, max_bytes: usize) {
    items.retain(|item| !item.is_empty() && item.len() <= max_bytes);
    items.truncate(max_items);
}

fn encode_metadata(mut meta: DocumentMetadata) -> Result<Vec<u8>, Failure> {
    let encoded = serde_json::to_vec(&meta).map_err(|_| Failure::Limit)?;
    if encoded.len() <= MAX_METADATA_BYTES {
        return Ok(encoded);
    }
    meta.shortened.reply = true;

    for (max_items, max_bytes) in [(16, 1024), (8, 512), (4, 256)] {
        shrink_vec(&mut meta.xmp.creators, max_items, max_bytes);
        drop_overlong_vec(&mut meta.xmp.identifiers, max_items, max_bytes);
        if shrink_opt(&mut meta.info.keywords, max_bytes) {
            meta.shortened.info_keywords = true;
        }
        if shrink_opt(&mut meta.info.subject, max_bytes) {
            meta.shortened.info_subject = true;
        }
        if shrink_opt(&mut meta.xmp.doi, max_bytes) {
            meta.shortened.xmp_doi = true;
        }
        if shrink_opt(&mut meta.xmp.isbn, max_bytes) {
            meta.shortened.xmp_isbn = true;
        }
        for field in [
            &mut meta.info.producer,
            &mut meta.info.creator,
            &mut meta.info.creation_date,
            &mut meta.info.mod_date,
            &mut meta.xmp.create_date,
            &mut meta.xmp.edition,
            &mut meta.xmp.container,
            &mut meta.xmp.publisher,
            &mut meta.xmp.date,
            &mut meta.xmp.title,
            &mut meta.info.author,
            &mut meta.info.title,
        ] {
            shrink_opt(field, max_bytes);
        }
        let encoded = serde_json::to_vec(&meta).map_err(|_| Failure::Limit)?;
        if encoded.len() <= MAX_METADATA_BYTES {
            return Ok(encoded);
        }
    }

    meta.xmp.identifiers.clear();
    meta.xmp.creators.clear();
    let clearers: [fn(&mut DocumentMetadata); 16] = [
        |m| m.info.keywords = None,
        |m| m.info.subject = None,
        |m| m.info.producer = None,
        |m| m.info.creator = None,
        |m| m.info.creation_date = None,
        |m| m.info.mod_date = None,
        |m| m.xmp.create_date = None,
        |m| m.xmp.edition = None,
        |m| m.xmp.container = None,
        |m| m.xmp.publisher = None,
        |m| m.xmp.date = None,
        |m| m.xmp.doi = None,
        |m| m.xmp.isbn = None,
        |m| m.xmp.title = None,
        |m| m.info.author = None,
        |m| m.info.title = None,
    ];
    for clear in clearers {
        clear(&mut meta);
        let encoded = serde_json::to_vec(&meta).map_err(|_| Failure::Limit)?;
        if encoded.len() <= MAX_METADATA_BYTES {
            return Ok(encoded);
        }
    }

    Err(Failure::Limit)
}

fn meta_text(b: &dyn PdfiumLibraryBindings, doc: *mut c_void, tag: &str) -> (Option<String>, bool) {
    let len = unsafe { b.FPDF_GetMetaText(doc.cast(), tag, std::ptr::null_mut(), 0) };
    if len <= 2 || len as usize > MAX_METADATA_FIELD_BYTES * 2 || len % 2 != 0 {
        return (None, false);
    }
    let mut units = vec![0u16; len as usize / 2];
    let written = unsafe { b.FPDF_GetMetaText(doc.cast(), tag, units.as_mut_ptr().cast(), len) };
    if written != len || units.pop() != Some(0) {
        return (None, false);
    }
    clean_meta_string(&String::from_utf16_lossy(&units))
}

fn is_image_only(b: &dyn PdfiumLibraryBindings, doc: *mut c_void, page_count: u32) -> bool {
    let checked = page_count.min(3);
    if checked == 0 {
        return false;
    }
    let mut saw_image = false;
    for index in 0..checked {
        let page = unsafe { b.FPDF_LoadPage(doc.cast(), index as i32) };
        if page.is_null() {
            return false;
        }
        let flags = page_content(b, page.cast());
        let has_text_or_error = match crop_box(b, page.cast()) {
            Some(crop) => page_has_visible_text(b, page.cast(), crop).unwrap_or(true),
            None => true,
        };
        unsafe { b.FPDF_ClosePage(page) };
        if has_text_or_error || flags & PAGE_OTHER_CONTENT != 0 {
            return false;
        }
        if flags & PAGE_IMAGES != 0 {
            saw_image = true;
        }
    }
    saw_image
}

fn page_has_text_reply(
    crop: Option<Rect>,
    check: impl FnOnce(Rect) -> Result<bool, Failure>,
) -> Result<Vec<u8>, Failure> {
    let crop = crop.ok_or(Failure::InvalidPage)?;
    check(crop).map(|has| vec![u8::from(has)])
}

fn scan_visible_text_chars(
    count: i32,
    limit: usize,
    mut is_visible: impl FnMut(i32) -> bool,
) -> Result<bool, Failure> {
    if count < 0 {
        return Err(Failure::Text);
    }
    let total = count as usize;
    let scan = total.min(limit);
    for index in 0..scan {
        if is_visible(index as i32) {
            return Ok(true);
        }
    }
    if total > limit {
        return Err(Failure::Text);
    }
    Ok(false)
}

fn page_has_visible_text(
    b: &dyn PdfiumLibraryBindings,
    page: *mut c_void,
    crop: Rect,
) -> Result<bool, Failure> {
    let text_page = unsafe { b.FPDFText_LoadPage(page.cast()) };
    if text_page.is_null() {
        return Err(Failure::Text);
    }
    let count = unsafe { b.FPDFText_CountChars(text_page) };
    let result = scan_visible_text_chars(count, MAX_CHARS, |index| {
        let scalar = unsafe { b.FPDFText_GetUnicode(text_page, index) };
        if let Some(ch) = char::from_u32(scalar)
            && !ch.is_whitespace()
            && !ch.is_control()
        {
            let mut raw = PdfRect {
                left: 0.0,
                top: 0.0,
                right: 0.0,
                bottom: 0.0,
            };
            let ok = unsafe {
                b.FPDFText_GetLooseCharBox(text_page, index, (&mut raw as *mut PdfRect).cast())
            };
            if ok != 0 {
                let rect = Rect {
                    left: raw.left,
                    bottom: raw.bottom,
                    right: raw.right,
                    top: raw.top,
                };
                if rect.valid() && rect.intersects(crop) {
                    return true;
                }
            }
        }
        false
    });
    unsafe { b.FPDFText_ClosePage(text_page) };
    result
}

fn clean_meta_string(raw: &str) -> (Option<String>, bool) {
    let mut out = String::new();
    let mut last_space = true;
    let mut truncated = false;
    for ch in raw.chars() {
        if is_forbidden_metadata_char(ch) && !ch.is_control() {
            continue;
        }
        let mapped = if ch.is_control() || ch.is_whitespace() {
            ' '
        } else {
            ch
        };
        if mapped == ' ' {
            if !last_space {
                if out.len() + 1 > MAX_METADATA_FIELD_BYTES {
                    continue;
                }
                out.push(' ');
                last_space = true;
            }
        } else {
            if out.len() + mapped.len_utf8() > MAX_METADATA_FIELD_BYTES {
                truncated = true;
                break;
            }
            out.push(mapped);
            last_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    ((!out.is_empty()).then_some(out), truncated)
}

fn read_slice_at(source: Source<'_>, offset: u64, max_len: usize) -> Option<Vec<u8>> {
    if offset >= source.len {
        return None;
    }
    let size = (source.len - offset).min(max_len as u64) as usize;
    let mut buf = Vec::new();
    buf.try_reserve_exact(size).ok()?;
    buf.resize(size, 0);
    source.file.read_exact_at(&mut buf, offset).ok()?;
    Some(buf)
}

fn find_last_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn skip_pdf_ws(bytes: &[u8], idx: usize) -> usize {
    skip_pdf_gap(bytes, idx, &mut 0)
}

/// `known` is where the last gap with a comment in it ended. A later comment that
/// starts before that place ends there too.
fn skip_pdf_gap(bytes: &[u8], mut idx: usize, known: &mut usize) -> usize {
    let mut comment = false;
    while idx < bytes.len() {
        match bytes[idx] {
            b' ' | b'\t' | b'\r' | b'\n' | 0x00 | 0x0c => {
                idx += 1;
                #[cfg(test)]
                END_MARKER_SCAN.set(END_MARKER_SCAN.get() + 1);
            }
            b'%' if idx < *known => return *known,
            b'%' => {
                #[cfg(test)]
                let start = idx;
                while idx < bytes.len() && !matches!(bytes[idx], b'\n' | b'\r') {
                    idx += 1;
                }
                #[cfg(test)]
                END_MARKER_SCAN.set(END_MARKER_SCAN.get() + idx - start);
                comment = true;
            }
            _ => break,
        }
    }
    if comment {
        *known = idx;
    }
    idx
}

fn parse_u64_at(bytes: &[u8], start: usize) -> Option<(u64, usize)> {
    let mut idx = skip_pdf_ws(bytes, start);
    let begin = idx;
    let mut value: u64 = 0;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() {
        value = value
            .checked_mul(10)?
            .checked_add(u64::from(bytes[idx] - b'0'))?;
        idx += 1;
    }
    (idx > begin).then_some((value, idx))
}

/// A whole number that may have a plus in front of it. Only object numbers can't.
fn parse_length_at(bytes: &[u8], start: usize) -> Option<(u64, usize)> {
    let at = skip_pdf_ws(bytes, start);
    match bytes.get(at..)? {
        [b'+', digit, ..] if digit.is_ascii_digit() => parse_u64_at(bytes, at + 1),
        _ => parse_u64_at(bytes, at),
    }
}

fn is_pdf_delimiter(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

fn pdf_word_end(b: u8) -> bool {
    b.is_ascii_whitespace() || b == 0 || is_pdf_delimiter(b)
}

fn pdf_keyword(bytes: &[u8], at: usize, word: &[u8]) -> bool {
    bytes[at..].starts_with(word)
        && (at == 0 || pdf_word_end(bytes[at - 1]))
        && bytes.get(at + word.len()).is_none_or(|&b| pdf_word_end(b))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Decode a PDF name token starting at `slash_pos` (handling `#XX` hex escapes).
/// Returns `(decoded_name_including_leading_slash, next_index)`.
fn decode_pdf_name_at(bytes: &[u8], slash_pos: usize) -> (Vec<u8>, usize) {
    let mut out = vec![b'/'];
    let mut idx = slash_pos + 1;
    while idx < bytes.len() {
        let b = bytes[idx];
        if b.is_ascii_whitespace() || b == 0 || is_pdf_delimiter(b) {
            break;
        }
        if b == b'#'
            && idx + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[idx + 1]), hex_val(bytes[idx + 2]))
        {
            out.push((hi << 4) | lo);
            idx += 3;
            continue;
        }
        out.push(b);
        idx += 1;
    }
    (out, idx)
}

fn find_pdf_name_value_start(dict: &[u8], key: &[u8], mut start: usize) -> Option<usize> {
    while start < dict.len() {
        let rel = dict[start..].iter().position(|&b| b == b'/')?;
        let slash = start + rel;
        let (decoded, after) = decode_pdf_name_at(dict, slash);
        if decoded == key {
            return Some(after);
        }
        start = after.max(slash + 1);
    }
    None
}

fn parse_indirect_ref(dict: &[u8], key: &[u8]) -> Option<(u32, u16)> {
    let mut cursor = 0;
    while let Some(after) = find_pdf_name_value_start(dict, key, cursor) {
        if let Some((obj, i1)) = parse_u64_at(dict, after)
            && let Some((gen_num, i2)) = parse_u64_at(dict, i1)
        {
            let i3 = skip_pdf_ws(dict, i2);
            if dict.get(i3) == Some(&b'R') {
                return Some((u32::try_from(obj).ok()?, u16::try_from(gen_num).ok()?));
            }
        }
        cursor = after;
    }
    None
}

/// Like [`parse_indirect_ref`], but only for `key` among the dictionary's own
/// keys, never a `/key` that a string or nested value happens to contain.
fn parse_top_level_indirect_ref(dict: &[u8], key: &[u8]) -> Option<(u32, u16)> {
    let at = find_top_level_dict_value(dict, key)?;
    let (obj, i1) = parse_u64_at(dict, at)?;
    let (gen_num, i2) = parse_u64_at(dict, i1)?;
    let i3 = skip_pdf_ws(dict, i2);
    (dict.get(i3) == Some(&b'R'))
        .then(|| Some((u32::try_from(obj).ok()?, u16::try_from(gen_num).ok()?)))
        .flatten()
}

fn parse_prev_offset(dict: &[u8]) -> Option<u64> {
    let pos = find_bytes(dict, b"/Prev")?;
    let (offset, _) = parse_u64_at(dict, pos + 5)?;
    Some(offset)
}

fn parse_last_startxref(source: Source<'_>) -> Option<u64> {
    const TAIL: usize = 64 * 1024;
    let start = source.len.saturating_sub(TAIL as u64);
    let buf = read_slice_at(source, start, TAIL)?;
    let pos = find_last_bytes(&buf, b"startxref")?;
    let (offset, _) = parse_u64_at(&buf, pos + b"startxref".len())?;
    (offset < source.len).then_some(offset)
}

/// The catalogue reference and the object offsets found along an xref chain.
type XrefChain = (
    Option<(u32, u16)>,
    std::collections::HashMap<(u32, u16), u64>,
);

fn collect_xref_chain(source: Source<'_>, start_offset: u64) -> XrefChain {
    const MAX_REVISIONS: usize = 16;
    const MAX_XREF_READ: usize = 512 * 1024;
    const MAX_ENTRIES: usize = 65_536;

    let mut root: Option<(u32, u16)> = None;
    let mut offsets = std::collections::HashMap::new();
    let mut visited = std::collections::HashSet::new();
    let mut next_offset = Some(start_offset);

    for _ in 0..MAX_REVISIONS {
        let Some(offset) = next_offset.take() else {
            break;
        };
        if !visited.insert(offset) {
            break;
        }
        let Some(chunk) = read_slice_at(source, offset, MAX_XREF_READ) else {
            break;
        };
        let i = skip_pdf_ws(&chunk, 0);
        if chunk[i..].starts_with(b"xref") {
            let mut pos = i + 4;
            let trailer_pos = find_bytes(&chunk[pos..], b"trailer").map(|p| pos + p);
            let table_end = trailer_pos.unwrap_or(chunk.len());
            while pos < table_end && offsets.len() < MAX_ENTRIES {
                pos = skip_pdf_ws(&chunk, pos);
                if pos >= table_end || !chunk[pos].is_ascii_digit() {
                    break;
                }
                let Some((first_obj, p1)) = parse_u64_at(&chunk, pos) else {
                    break;
                };
                let Some((count, mut p2)) = parse_u64_at(&chunk, p1) else {
                    break;
                };
                let count = count.min((MAX_ENTRIES - offsets.len()) as u64);
                for k in 0..count {
                    p2 = skip_pdf_ws(&chunk, p2);
                    let Some((entry_off, q1)) = parse_u64_at(&chunk, p2) else {
                        break;
                    };
                    let Some((entry_gen, q2)) = parse_u64_at(&chunk, q1) else {
                        break;
                    };
                    let q3 = skip_pdf_ws(&chunk, q2);
                    if q3 >= table_end {
                        break;
                    }
                    let kind = chunk[q3];
                    p2 = q3 + 1;
                    if kind == b'n'
                        && let Ok(obj) = u32::try_from(first_obj.saturating_add(k))
                        && let Ok(gen_num) = u16::try_from(entry_gen)
                    {
                        offsets.entry((obj, gen_num)).or_insert(entry_off);
                    }
                }
                pos = p2;
            }
            if let Some(tpos) = trailer_pos {
                let trailer = &chunk[tpos..];
                if root.is_none() {
                    root = parse_indirect_ref(trailer, b"/Root");
                }
                next_offset = parse_prev_offset(trailer);
            }
        } else {
            let header_end = find_bytes(&chunk, b"stream").unwrap_or(chunk.len().min(4096));
            let dict = &chunk[..header_end];
            if root.is_none() {
                root = parse_indirect_ref(dict, b"/Root");
            }
            next_offset = parse_prev_offset(dict);
        }
    }

    (root, offsets)
}

fn find_indirect_object_end(buf: &[u8]) -> Option<usize> {
    let mut idx = 0;
    while idx < buf.len() {
        idx = skip_pdf_ws_and_comments(buf, idx);
        if idx >= buf.len() {
            return None;
        }
        if pdf_keyword(buf, idx, b"endobj") {
            return Some(idx + b"endobj".len());
        }
        let next = skip_pdf_value(buf, idx);
        idx = if next > idx { next } else { idx + 1 };
    }
    None
}

fn find_pdf_dict_start(bytes: &[u8]) -> Option<usize> {
    let mut idx = 0;
    while idx < bytes.len() {
        idx = skip_pdf_ws_and_comments(bytes, idx);
        if idx >= bytes.len() {
            return None;
        }
        if bytes[idx..].starts_with(b"<<") {
            return Some(idx);
        }
        let next = skip_pdf_value(bytes, idx);
        idx = if next > idx { next } else { idx + 1 };
    }
    None
}

fn parse_pdf_dict_slice(bytes: &[u8]) -> Option<(usize, usize)> {
    let dict_start = find_pdf_dict_start(bytes)?;
    let mut idx = dict_start + 2;
    let mut depth = 1usize;
    while idx < bytes.len() && depth > 0 {
        idx = skip_pdf_ws_and_comments(bytes, idx);
        if idx >= bytes.len() {
            return None;
        }
        match bytes[idx] {
            b'(' => idx = skip_pdf_literal_string(bytes, idx),
            b'<' if bytes.get(idx + 1) == Some(&b'<') => {
                depth += 1;
                idx += 2;
            }
            b'<' => idx = skip_pdf_hex_string(bytes, idx),
            b'>' if bytes.get(idx + 1) == Some(&b'>') => {
                depth -= 1;
                idx += 2;
            }
            _ => idx += 1,
        }
    }
    (depth == 0).then_some((dict_start, idx))
}

fn read_indirect_object(
    source: Source<'_>,
    offsets: &std::collections::HashMap<(u32, u16), u64>,
    target: (u32, u16),
    max_len: usize,
) -> Option<Vec<u8>> {
    if let Some(&offset) = offsets.get(&target) {
        let buf = read_slice_at(source, offset, max_len)?;
        let end = find_indirect_object_end(&buf).unwrap_or(buf.len());
        return Some(buf[..end].to_vec());
    }
    None
}

fn skip_pdf_ws_and_comments(bytes: &[u8], mut idx: usize) -> usize {
    loop {
        idx = skip_pdf_ws(bytes, idx);
        if bytes.get(idx) == Some(&b'%') {
            idx += 1;
            while idx < bytes.len() && !matches!(bytes[idx], b'\r' | b'\n') {
                idx += 1;
            }
            continue;
        }
        return idx;
    }
}

fn skip_pdf_literal_string(bytes: &[u8], mut idx: usize) -> usize {
    idx += 1;
    let mut depth = 1usize;
    while idx < bytes.len() && depth > 0 {
        match bytes[idx] {
            b'\\' => idx = (idx + 2).min(bytes.len()),
            b'(' => {
                depth += 1;
                idx += 1;
            }
            b')' => {
                depth -= 1;
                idx += 1;
            }
            _ => idx += 1,
        }
    }
    idx
}

fn skip_pdf_hex_string(bytes: &[u8], mut idx: usize) -> usize {
    idx += 1;
    while idx < bytes.len() && bytes[idx] != b'>' {
        idx += 1;
    }
    (idx + 1).min(bytes.len())
}

fn skip_pdf_value(bytes: &[u8], start: usize) -> usize {
    let mut idx = skip_pdf_ws_and_comments(bytes, start);
    if idx >= bytes.len() {
        return idx;
    }
    match bytes[idx] {
        b'(' => skip_pdf_literal_string(bytes, idx),
        b'<' if bytes.get(idx + 1) == Some(&b'<') => {
            idx += 2;
            let mut depth = 1usize;
            while idx < bytes.len() && depth > 0 {
                idx = skip_pdf_ws_and_comments(bytes, idx);
                if idx >= bytes.len() {
                    break;
                }
                match bytes[idx] {
                    b'(' => idx = skip_pdf_literal_string(bytes, idx),
                    b'<' if bytes.get(idx + 1) == Some(&b'<') => {
                        depth += 1;
                        idx += 2;
                    }
                    b'<' => idx = skip_pdf_hex_string(bytes, idx),
                    b'>' if bytes.get(idx + 1) == Some(&b'>') => {
                        depth -= 1;
                        idx += 2;
                    }
                    _ => idx += 1,
                }
            }
            idx
        }
        b'<' => skip_pdf_hex_string(bytes, idx),
        b'[' => {
            idx += 1;
            let mut depth = 1usize;
            while idx < bytes.len() && depth > 0 {
                idx = skip_pdf_ws_and_comments(bytes, idx);
                if idx >= bytes.len() {
                    break;
                }
                match bytes[idx] {
                    b'(' => idx = skip_pdf_literal_string(bytes, idx),
                    // A nested dictionary is one whole value, strings and all.
                    b'<' if bytes.get(idx + 1) == Some(&b'<') => {
                        idx = skip_pdf_value(bytes, idx);
                    }
                    b'<' => idx = skip_pdf_hex_string(bytes, idx),
                    b'[' => {
                        depth += 1;
                        idx += 1;
                    }
                    b']' => {
                        depth -= 1;
                        idx += 1;
                    }
                    _ => idx += 1,
                }
            }
            idx
        }
        b'/' => decode_pdf_name_at(bytes, idx).1,
        _ => {
            while idx < bytes.len()
                && !bytes[idx].is_ascii_whitespace()
                && bytes[idx] != 0
                && !is_pdf_delimiter(bytes[idx])
            {
                idx += 1;
            }
            idx
        }
    }
}

fn find_top_level_dict_value(dict: &[u8], key: &[u8]) -> Option<usize> {
    let mut idx = 0;
    while idx < dict.len() {
        idx = skip_pdf_ws_and_comments(dict, idx);
        if idx >= dict.len() {
            return None;
        }
        if dict[idx..].starts_with(b"<<") {
            idx += 2;
            break;
        }
        let next = skip_pdf_value(dict, idx);
        idx = if next > idx { next } else { idx + 1 };
    }
    while idx < dict.len() {
        idx = skip_pdf_ws_and_comments(dict, idx);
        if idx >= dict.len() || dict[idx..].starts_with(b">>") {
            return None;
        }
        if dict[idx] == b'/' {
            let (decoded, after_key) = decode_pdf_name_at(dict, idx);
            let val_start = skip_pdf_ws_and_comments(dict, after_key);
            if decoded == key {
                return Some(val_start);
            }
            let next = skip_pdf_value(dict, val_start);
            idx = if next > val_start {
                next
            } else {
                val_start + 1
            };
        } else {
            let next = skip_pdf_value(dict, idx);
            idx = if next > idx { next } else { idx + 1 };
        }
    }
    None
}

fn parse_stream_length(
    dict: &[u8],
    resolve: impl FnOnce((u32, u16)) -> Option<usize>,
) -> Result<Option<usize>, ()> {
    let Some(val_start) = find_top_level_dict_value(dict, b"/Length") else {
        return Ok(None);
    };
    let (obj, i1) = parse_length_at(dict, val_start).ok_or(())?;
    let i1_ws = skip_pdf_ws_and_comments(dict, i1);
    if let Some((gen_num, i2)) = parse_u64_at(dict, i1_ws) {
        let i3 = skip_pdf_ws_and_comments(dict, i2);
        if dict.get(i3) == Some(&b'R')
            && dict
                .get(i3 + 1)
                .is_none_or(|&b| b.is_ascii_whitespace() || b == 0 || is_pdf_delimiter(b))
        {
            let len_ref = (
                u32::try_from(obj).map_err(|_| ())?,
                u16::try_from(gen_num).map_err(|_| ())?,
            );
            return resolve(len_ref).map(Some).ok_or(());
        }
    }
    usize::try_from(obj).map(Some).map_err(|_| ())
}

fn stream_data_start(bytes: &[u8], dict_end: usize) -> Option<usize> {
    let stream = skip_pdf_ws(bytes, dict_end);
    if !pdf_keyword(bytes, stream, b"stream") {
        return None;
    }
    let data = stream + b"stream".len();
    match bytes.get(data..) {
        Some([b'\r', b'\n', ..]) => Some(data + 2),
        Some([b'\n', ..]) => Some(data + 1),
        _ => None,
    }
}

#[cfg(test)]
thread_local! {
    static END_MARKER_SCAN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const END_STREAM: &[u8] = b"endstream";

/// A declared length has priority over any marker in the data.
fn stream_data_end(bytes: &[u8], declared: Option<usize>) -> Option<(usize, usize)> {
    if let Some(len) = declared {
        let at = skip_pdf_ws(bytes, len);
        let end = at.checked_add(END_STREAM.len())?;
        return (bytes.get(at..end) == Some(END_STREAM)
            && bytes.get(end).is_none_or(|&b| pdf_word_end(b)))
        .then_some((len, end));
    }
    // Older PDFs can lack a length. Check the end of the object as well.
    // A comment can have many apparent markers. Traverse what follows it once.
    let mut gap_end = 0;
    for (at, &byte) in bytes.iter().enumerate() {
        if byte == b'e' && pdf_keyword(bytes, at, END_STREAM) {
            let end = at + END_STREAM.len();
            let object_end = skip_pdf_gap(bytes, end, &mut gap_end);
            if pdf_keyword(bytes, object_end, b"endobj") {
                return Some((at, end));
            }
        }
    }
    None
}

fn read_active_catalog_xmp(
    source: Source<'_>,
    max_packet: usize,
) -> Option<(XmpMetadata, ShortenedMetadata)> {
    let startxref = parse_last_startxref(source)?;
    let (root_ref, offsets) = collect_xref_chain(source, startxref);
    let root_ref = root_ref?;
    let catalog = read_indirect_object(source, &offsets, root_ref, 64 * 1024)?;
    let cat_dict = match parse_pdf_dict_slice(&catalog) {
        Some((cat_start, cat_end)) => &catalog[cat_start..cat_end],
        None => {
            // Catalog exceeded the bounded read window; scan its top-level prefix
            // and avoid falling back to stale raw packets if /Metadata wasn't reached.
            let pos = find_pdf_dict_start(&catalog)?;
            &catalog[pos..]
        }
    };
    let Some(meta_ref) = parse_top_level_indirect_ref(cat_dict, b"/Metadata") else {
        return Some((XmpMetadata::default(), ShortenedMetadata::default()));
    };
    let &meta_offset = offsets.get(&meta_ref)?;
    let meta_raw = read_slice_at(source, meta_offset, max_packet + 4096)?;
    let Some((dict_start, dict_end)) = parse_pdf_dict_slice(&meta_raw) else {
        return Some(Default::default());
    };
    let dict = &meta_raw[dict_start..dict_end];
    if find_top_level_dict_value(dict, b"/Filter").is_some() {
        return Some((XmpMetadata::default(), ShortenedMetadata::default()));
    }
    let Some(data_start) = stream_data_start(&meta_raw, dict_end) else {
        return Some(Default::default());
    };
    let rest = &meta_raw[data_start..];
    let Ok(declared) = parse_stream_length(dict, |id| {
        let raw = read_indirect_object(source, &offsets, id, 256)?;
        let (found, after) = object_header(&raw, skip_pdf_ws(&raw, 0))?;
        let (len, end) = parse_length_at(&raw, after)?;
        if found != id || !pdf_keyword(&raw, skip_pdf_ws(&raw, end), b"endobj") {
            return None;
        }
        usize::try_from(len).ok()
    }) else {
        return Some(Default::default());
    };
    let Some((data_end, _)) = stream_data_end(rest, declared) else {
        return Some(Default::default());
    };
    if declared.is_some() && data_end > max_packet {
        return Some(Default::default());
    }
    let stream_bytes = &rest[..data_end.min(max_packet)];
    let mut packets = xmp_packets(stream_bytes, max_packet);
    let agreed = packets
        .next()
        .filter(|first| packets.all(|packet| packet == *first));
    Some(agreed.map_or_else(Default::default, parse_xmp))
}

fn read_xmp(source: Source<'_>) -> (XmpMetadata, ShortenedMetadata) {
    const WINDOW: u64 = 2 * 1024 * 1024;
    const MAX_PACKET: usize = 256 * 1024;
    if let Some(xmp) = read_active_catalog_xmp(source, MAX_PACKET) {
        return xmp;
    }
    let ranges: Vec<(u64, usize)> = if source.len <= WINDOW * 2 {
        vec![(0, source.len as usize)]
    } else {
        vec![(0, WINDOW as usize), (source.len - WINDOW, WINDOW as usize)]
    };
    let mut windows = Vec::new();
    for (offset, size) in ranges {
        let Some(bytes) = read_slice_at(source, offset, size) else {
            return Default::default();
        };
        windows.push((offset, bytes));
    }
    scan_windows(&windows, MAX_PACKET, Some(source)).map_or_else(Default::default, parse_xmp)
}

/// Packets found without an object list.
#[derive(Default)]
struct FoundPackets<'a> {
    /// The latest of each object, or nothing if it can't be read or trusted.
    named: std::collections::HashMap<(u32, u16), Option<&'a str>>,
    unnamed: Option<&'a str>,
    /// The object being read, and its first packet.
    header: Option<(u32, u16)>,
    first: Option<&'a str>,
}

impl<'a> FoundPackets<'a> {
    fn object(&mut self, header: Option<(u32, u16)>) {
        (self.header, self.first) = (header, None);
    }

    /// Two that differ in one object can't be trusted. Only a rewrite settles it.
    fn add(&mut self, packet: &'a str) -> Option<()> {
        let Some(id) = self.header else {
            return (*self.unnamed.get_or_insert(packet) == packet).then_some(());
        };
        if self.first.is_none() {
            self.first = Some(packet);
            self.named.insert(id, Some(packet));
        } else if self.first != Some(packet) {
            self.named.insert(id, None);
        }
        Some(())
    }
}

/// Could the stream that a window begins in be a newer copy of what was found? Its header is looked
/// for in the short `prefix` before the window. `fragment` is the stream's end.
fn replaces(found: &FoundPackets<'_>, prefix: &[u8], fragment: &[u8]) -> bool {
    match spanning_header(prefix, fragment) {
        Spans::Metadata => true,
        Spans::Other(id) => found.unnamed.is_some() || found.named.contains_key(&id),
        // Most often it's a long picture. Details end with one of these. They're never read here.
        Spans::Unknown => [&b"rdf:RDF"[..], b"xpacket", b"xmpmeta"]
            .iter()
            .any(|word| fragment.windows(word.len()).any(|w| w == *word)),
    }
}

/// What a window begins in the middle of.
enum Spans {
    Metadata,
    Other((u32, u16)),
    Unknown,
}

/// Check only the short lookback for the header, never the XML itself.
fn spanning_header(prefix: &[u8], fragment: &[u8]) -> Spans {
    for (at, &b) in prefix.iter().enumerate() {
        if !b.is_ascii_digit() || at == 0 || !pdf_word_end(prefix[at - 1]) {
            continue;
        }
        let Some((id, after)) = object_header(prefix, at) else {
            continue;
        };
        let dict = &prefix[skip_pdf_ws(prefix, after)..];
        if !dict.starts_with(b"<<") {
            continue;
        }
        let Some((_, end)) = parse_pdf_dict_slice(dict) else {
            continue;
        };
        let Some(data) = stream_data_start(dict, end) else {
            continue;
        };
        // A cut metadata object is unreadable, even under a new number.
        if let Some(kind) = find_top_level_dict_value(&dict[..end], b"/Type")
            && dict.get(kind) == Some(&b'/')
            && decode_pdf_name_at(dict, kind).0 == b"/Metadata"
        {
            return Spans::Metadata;
        }
        // Words in a picture's data can look like a header. The right one's length leads to the end.
        let ends = || {
            let len = parse_stream_length(&dict[..end], |_| None).ok()??;
            let remaining = len.checked_sub(dict.len().checked_sub(data)?)?;
            if remaining > fragment.len() {
                return None;
            }
            let (_, close) = stream_data_end(fragment, Some(remaining))?;
            (fragment.get(skip_pdf_ws(fragment, close)..) == Some(b"endobj")).then_some(())
        };
        if ends().is_some() {
            return Spans::Other(id);
        }
    }
    Spans::Unknown
}

/// A gap can hide the beginning of a stream. If the first stream boundary
/// is a closing one, resume at its end, past any apparent PDF or XML in it.
fn tail_start(buf: &[u8]) -> usize {
    let mut gap_end = 0;
    for (at, &byte) in buf.iter().enumerate() {
        if byte == b'>' && buf[at..].starts_with(b">>") {
            let next = skip_pdf_gap(buf, at + 2, &mut gap_end);
            if pdf_keyword(buf, next, b"stream") {
                break;
            }
        }
        if byte == b'e' && pdf_keyword(buf, at, END_STREAM) {
            let end = skip_pdf_gap(buf, at + END_STREAM.len(), &mut gap_end);
            if pdf_keyword(buf, end, b"endobj") {
                return end + b"endobj".len();
            }
        }
    }
    0
}

/// A forward reference needs a candidate before we can skip the data.
/// Index small integer objects once. Don't trust a candidate until the
/// ordinary scan also reaches its header outside strings and streams.
#[derive(Default)]
struct Lengths {
    candidates: std::collections::HashMap<(u32, u16), Option<usize>>,
    seen: std::collections::HashMap<(u32, u16), Option<usize>>,
    used: std::collections::HashSet<(u32, u16)>,
}

fn integer_object(buf: &[u8], after: usize) -> Option<usize> {
    let (len, end) = parse_length_at(buf, after)?;
    pdf_keyword(buf, skip_pdf_ws(buf, end), b"endobj").then_some(())?;
    len.try_into().ok()
}

impl Lengths {
    fn resolve(&mut self, buf: &[u8], id: (u32, u16)) -> Option<usize> {
        if self.used.is_empty() {
            for (pos, &b) in buf.iter().enumerate() {
                if b.is_ascii_digit() && (pos == 0 || pdf_word_end(buf[pos - 1])) {
                    let part = &buf[pos..buf.len().min(pos + 256)];
                    if let Some((key, after)) = object_header(part, 0)
                        && let Some(len) = integer_object(part, after)
                    {
                        self.candidates
                            .entry(key)
                            .and_modify(|v| {
                                if *v != Some(len) {
                                    *v = None;
                                }
                            })
                            .or_insert(Some(len));
                    }
                }
            }
        }
        self.used.insert(id);
        self.candidates.get(&id).copied().flatten()
    }

    fn confirmed(&self) -> bool {
        self.used
            .iter()
            .all(|id| self.seen.get(id) == self.candidates.get(id))
    }
}

/// Without an object list, accept only packets that agree after rewrites.
/// Each window starts a new scan. Only object identities cross a gap.
fn scan_windows<'a>(
    windows: &'a [(u64, Vec<u8>)],
    max_len: usize,
    source: Option<Source<'_>>,
) -> Option<&'a str> {
    let mut found = FoundPackets::default();
    let mut inside_data_until = 0u64;
    for (window, (offset, buf)) in windows.iter().enumerate() {
        let mut pos = (inside_data_until.saturating_sub(*offset)).min(buf.len() as u64) as usize;
        if window > 0 && pos == 0 {
            pos = tail_start(buf);
            // The skipped stream could be a newer copy of an earlier packet.
            if pos > 0 && (found.unnamed.is_some() || !found.named.is_empty()) {
                let back = offset.saturating_sub(windows[0].1.len() as u64).min(4096);
                let prefix = match source {
                    Some(source) => read_slice_at(source, offset - back, back as usize)?,
                    None => Vec::new(),
                };
                if replaces(&found, &prefix, &buf[..pos]) {
                    return None;
                }
            }
        }
        let searchable = &buf[pos..];
        let mut lengths = Lengths::default();
        found.object(None);
        let mut scan = XmpScan::default();
        while pos < buf.len() {
            if buf[pos] == b'<'
                && let Some(packet) = scan.at(buf, pos, max_len)
            {
                found.add(packet)?;
                pos += packet.len();
                continue;
            }
            match buf[pos] {
                b'<' if buf[pos..].starts_with(b"<<") => {
                    let Some((_, end)) = parse_pdf_dict_slice(&buf[pos..]) else {
                        // A dictionary can straddle the gap. Its object header
                        // already invalidated an earlier version, if any.
                        if windows.len() > 1 {
                            break;
                        }
                        return None;
                    };
                    let dict = &buf[pos..pos + end];
                    pos += end;
                    let typed = find_top_level_dict_value(dict, b"/Type")
                        .filter(|&at| dict.get(at) == Some(&b'/'))
                        .map(|at| decode_pdf_name_at(dict, at).0);
                    let metadata = typed.as_deref() == Some(b"/Metadata");
                    if let Some(id) = found.header.filter(|_| metadata) {
                        found.named.insert(id, None);
                    }
                    let Some(data) = stream_data_start(buf, pos) else {
                        if metadata || pdf_keyword(buf, skip_pdf_ws(buf, pos), b"stream") {
                            return None;
                        }
                        continue;
                    };
                    let declared =
                        parse_stream_length(dict, |id| lengths.resolve(searchable, id)).ok()?;
                    let rest = &buf[data..];
                    if let Some(len) = declared {
                        if len > rest.len() {
                            inside_data_until =
                                offset.checked_add(data as u64)?.checked_add(len as u64)?;
                            break;
                        }
                        let closing = &rest[skip_pdf_ws(rest, len)..];
                        if window + 1 < windows.len()
                            && closing.len() < END_STREAM.len()
                            && END_STREAM.starts_with(closing)
                        {
                            break;
                        }
                    }
                    let (len, after) = stream_data_end(rest, declared)?;
                    if (metadata || typed.is_none())
                        && find_top_level_dict_value(dict, b"/Filter").is_none()
                    {
                        for packet in xmp_packets(&buf[data..data + len], max_len) {
                            found.add(packet)?;
                        }
                    }
                    pos = data + after;
                }
                b'(' => pos = skip_pdf_literal_string(buf, pos),
                b'%' => pos = skip_pdf_ws_and_comments(buf, pos),
                b'/' => {
                    pos += 1;
                    pos += buf[pos..].iter().take_while(|&&b| !pdf_word_end(b)).count();
                }
                b'e' if pdf_keyword(buf, pos, b"endobj") => {
                    found.object(None);
                    pos += b"endobj".len();
                }
                b'0'..=b'9' if pos == 0 || pdf_word_end(buf[pos - 1]) => {
                    if let Some((id, after)) = object_header(buf, pos) {
                        if let Some(old) = found.named.get_mut(&id) {
                            *old = None;
                        }
                        let value = integer_object(buf, after);
                        lengths
                            .seen
                            .entry(id)
                            .and_modify(|v| *v = None)
                            .or_insert(value);
                        found.object(Some(id));
                        pos = after;
                    } else {
                        pos += 1;
                    }
                }
                _ => pos += 1,
            }
        }
        if !lengths.confirmed() {
            return None;
        }
    }
    let mut agreed = found.unnamed;
    for latest in found.named.into_values() {
        let packet = latest?;
        if agreed.is_some_and(|old| old != packet) {
            return None;
        }
        agreed = Some(packet);
    }
    agreed
}

fn object_header(buf: &[u8], pos: usize) -> Option<((u32, u16), usize)> {
    let (number, pos) = parse_u64_at(buf, pos)?;
    let (generation, pos) = parse_u64_at(buf, pos)?;
    let obj = skip_pdf_ws(buf, pos);
    if !pdf_keyword(buf, obj, b"obj") {
        return None;
    }
    Some((
        (number.try_into().ok()?, generation.try_into().ok()?),
        obj + b"obj".len(),
    ))
}

/// The first packet and where it starts.
/// The packets in this data, without the ones inside another.
fn xmp_packets(haystack: &[u8], max_len: usize) -> impl Iterator<Item = &str> {
    let mut scan = XmpScan::default();
    let mut at = 0;
    std::iter::from_fn(move || {
        while let Some(n) = haystack[at..].iter().position(|&b| b == b'<') {
            at += n;
            if let Some(packet) = scan.at(haystack, at, max_len) {
                at += packet.len();
                return Some(packet);
            }
            at += 1;
        }
        None
    })
}

/// Closing tags and invalid bytes already seen in this read window.
#[derive(Default)]
struct XmpScan {
    scanned: [usize; 2],
    invalid_until: [usize; 2],
}

impl XmpScan {
    fn at<'a>(&mut self, bytes: &'a [u8], start: usize, max_len: usize) -> Option<&'a str> {
        const TAGS: [(&[u8], &[u8]); 2] = [
            (b"<x:xmpmeta", b"</x:xmpmeta>"),
            (b"<rdf:RDF", b"</rdf:RDF>"),
        ];
        for (i, (open, close)) in TAGS.into_iter().enumerate() {
            if start < self.invalid_until[i] || !bytes[start..].starts_with(open) {
                continue;
            }
            let stop = bytes.len().min(start.saturating_add(max_len));
            let from = start.max(self.scanned[i]);
            if let Some(n) = find_bytes(&bytes[from..stop], close) {
                self.scanned[i] = from + n;
                let end = from + n + close.len();
                match std::str::from_utf8(&bytes[start..end]) {
                    Ok(packet) => return Some(packet),
                    // Every opening before this bad byte has the same bad prefix.
                    Err(error) => self.invalid_until[i] = start + error.valid_up_to() + 1,
                }
            } else {
                // A later packet may end just beyond this one's limit.
                self.scanned[i] = stop.saturating_sub(close.len() - 1);
            }
        }
        None
    }
}

#[cfg(test)]
thread_local! {
    static XMP_SCAN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[test]
fn r3_app_invalid_xmp() {
    let mut data = b"<rdf:RDF>".repeat(1000);
    data.push(255);
    data.extend_from_slice(b"</rdf:RDF><rdf:RDF>Hill</rdf:RDF>");
    XMP_SCAN.set(0);
    let packet = xmp_packets(&data, data.len()).next().unwrap();
    assert_eq!(packet, "<rdf:RDF>Hill</rdf:RDF>");
    assert!(XMP_SCAN.get() < 4 * data.len());
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    let mut windows = haystack.windows(needle.len());
    #[cfg(test)]
    let count = windows.len();
    let found = windows.position(|w| w == needle);
    #[cfg(test)]
    XMP_SCAN.set(XMP_SCAN.get() + found.map_or(count, |i| i + 1));
    found
}

fn parse_xmp(xml: &str) -> (XmpMetadata, ShortenedMetadata) {
    let mut shortened = ShortenedMetadata::default();
    let mut xmp = XmpMetadata {
        title: xmp_list(xml, "dc:title")
            .into_iter()
            .next()
            .or_else(|| xmp_attr(xml, "dc:title")),
        creators: xmp_list(xml, "dc:creator"),
        ..Default::default()
    };
    if xmp.creators.is_empty()
        && let Some(creator) = xmp_attr(xml, "dc:creator")
    {
        xmp.creators.push(creator);
    }
    xmp.publisher = xmp_list(xml, "dc:publisher")
        .into_iter()
        .next()
        .or_else(|| xmp_attr(xml, "dc:publisher"));
    xmp.date = xmp_list(xml, "dc:date")
        .into_iter()
        .next()
        .or_else(|| xmp_attr(xml, "dc:date"));
    xmp.create_date = xmp_scalar(xml, "xmp:CreateDate");

    for tag in ["prism:doi", "pdfx:doi", "crossmark:DOI"] {
        let (val, cut) = xmp_scalar_flagged(xml, tag);
        if val.is_some() {
            xmp.doi = val;
            shortened.xmp_doi = cut;
            break;
        }
    }
    let (isbn, isbn_cut) = xmp_scalar_flagged(xml, "prism:isbn");
    xmp.isbn = isbn;
    shortened.xmp_isbn = isbn_cut;

    xmp.container = xmp_scalar(xml, "prism:publicationName");
    xmp.edition = xmp_scalar(xml, "prism:edition").or_else(|| xmp_scalar(xml, "bibo:edition"));

    // Discard overlong dc:identifier entries before tokenization so a cut at
    // MAX_METADATA_FIELD_BYTES can never produce a partial DOI/ISBN while
    // leaving separate intact identifiers usable.
    let id_entries = xmp_list_flagged(xml, "dc:identifier");
    if id_entries.is_empty() {
        let (val, cut) = xmp_attr_flagged(xml, "dc:identifier");
        if let Some(id) = val
            && !cut
        {
            xmp.identifiers.push(id);
        }
    } else {
        for (id, cut) in id_entries {
            if !cut {
                xmp.identifiers.push(id);
            }
        }
    }

    xmp.creators.truncate(MAX_METADATA_LIST);
    xmp.identifiers.truncate(MAX_METADATA_LIST);
    (xmp, shortened)
}

fn xmp_scalar(xml: &str, tag: &str) -> Option<String> {
    xmp_scalar_flagged(xml, tag).0
}

fn xmp_scalar_flagged(xml: &str, tag: &str) -> (Option<String>, bool) {
    if let Some((val, cut)) = xmp_list_flagged(xml, tag).into_iter().next() {
        return (Some(val), cut);
    }
    xmp_attr_flagged(xml, tag)
}

fn xmp_list(xml: &str, tag: &str) -> Vec<String> {
    xmp_list_flagged(xml, tag)
        .into_iter()
        .map(|(v, _)| v)
        .collect()
}

fn xmp_list_flagged(xml: &str, tag: &str) -> Vec<(String, bool)> {
    let Some(body) = element_body(xml, tag) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    let mut rest = body;
    while let Some((item, after)) = next_element_body(rest, "rdf:li") {
        let (cleaned, cut) = clean_meta_string(&decode_xml_entities(item));
        if let Some(cleaned) = cleaned {
            items.push((cleaned, cut));
            if items.len() >= MAX_METADATA_LIST {
                break;
            }
        }
        rest = after;
    }
    if items.is_empty() && !body.contains('<') {
        let (cleaned, cut) = clean_meta_string(&decode_xml_entities(body));
        if let Some(cleaned) = cleaned {
            items.push((cleaned, cut));
        }
    }
    items
}

fn element_body<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    next_element_body(xml, tag).map(|(body, _)| body)
}

fn next_element_body<'a>(xml: &'a str, tag: &str) -> Option<(&'a str, &'a str)> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut search = xml;
    while let Some(pos) = search.find(&open) {
        let after_tag = &search[pos + open.len()..];
        let next_byte = after_tag.as_bytes().first().copied();
        if !matches!(next_byte, Some(b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n')) {
            search = after_tag;
            continue;
        }
        let open_end = after_tag.find('>')?;
        if after_tag[..open_end].trim_end().ends_with('/') {
            search = &after_tag[open_end + 1..];
            continue;
        }
        let content = &after_tag[open_end + 1..];
        let close_pos = content.find(&close)?;
        let body = &content[..close_pos];
        let remaining = &content[close_pos + close.len()..];
        return Some((body, remaining));
    }
    None
}

fn xmp_attr(xml: &str, attr: &str) -> Option<String> {
    xmp_attr_flagged(xml, attr).0
}

fn xmp_attr_flagged(xml: &str, attr: &str) -> (Option<String>, bool) {
    for quote in ['"', '\''] {
        let needle = format!("{attr}={quote}");
        let mut search = xml;
        while let Some(pos) = search.find(&needle) {
            let preceded_ok = pos == 0
                || search.as_bytes()[pos - 1].is_ascii_whitespace()
                || search.as_bytes()[pos - 1] == b'<';
            let rest = &search[pos + needle.len()..];
            if preceded_ok && let Some(end) = rest.find(quote) {
                let (cleaned, cut) = clean_meta_string(&decode_xml_entities(&rest[..end]));
                if let Some(cleaned) = cleaned {
                    return (Some(cleaned), cut);
                }
            }
            search = rest;
        }
    }
    (None, false)
}

fn decode_xml_entities(input: &str) -> String {
    const MAX_NAMED_ENTITY_LEN: usize = 12;
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let Some(rel) = bytes[i..].iter().position(|&b| b == b'&') else {
            out.push_str(&input[i..]);
            break;
        };
        let amp = i + rel;
        out.push_str(&input[i..amp]);
        let start = amp + 1;
        if bytes.get(start) == Some(&b'#') {
            let (radix, mut j) = match bytes.get(start + 1) {
                Some(b'x' | b'X') => (16u32, start + 2),
                _ => (10u32, start + 1),
            };
            let mut value: u32 = 0;
            let mut saw_digit = false;
            let mut overflow = false;
            while j < bytes.len() {
                let digit = match bytes[j] {
                    b'0'..=b'9' => Some(u32::from(bytes[j] - b'0')),
                    b'a'..=b'f' if radix == 16 => Some(u32::from(bytes[j] - b'a' + 10)),
                    b'A'..=b'F' if radix == 16 => Some(u32::from(bytes[j] - b'A' + 10)),
                    _ => None,
                };
                let Some(d) = digit else {
                    break;
                };
                saw_digit = true;
                if !overflow {
                    match value.checked_mul(radix).and_then(|v| v.checked_add(d)) {
                        Some(next) => value = next,
                        None => overflow = true,
                    }
                }
                j += 1;
            }
            if saw_digit && bytes.get(j) == Some(&b';') {
                if !overflow && let Some(ch) = char::from_u32(value) {
                    out.push(ch);
                    i = j + 1;
                    continue;
                }
                out.push_str(&input[amp..=j]);
                i = j + 1;
                continue;
            }
            // Malformed numeric reference: copy scanned non-'&' prefix in one pass.
            out.push_str(&input[amp..j]);
            i = j;
            continue;
        }
        let max_end = (start + MAX_NAMED_ENTITY_LEN).min(bytes.len());
        let mut semi = None;
        for (offset, &b) in bytes[start..max_end].iter().enumerate() {
            if b == b';' {
                semi = Some(start + offset);
                break;
            }
            if !b.is_ascii_alphanumeric() {
                break;
            }
        }
        if let Some(end) = semi {
            let decoded = match &input[start..end] {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                i = end + 1;
                continue;
            }
        }
        out.push('&');
        i = start;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document_xmp_packet(windows: &[(u64, Vec<u8>)], max_len: usize) -> Option<&str> {
        scan_windows(windows, max_len, None)
    }

    #[test]
    fn rc36_cr249_015() {
        let mut meta = DocumentMetadata::default();
        meta.info.title = Some("Readable Book".to_string());
        let creator = "é".repeat(MAX_METADATA_FIELD_BYTES / "é".len());
        assert_eq!(creator.len(), MAX_METADATA_FIELD_BYTES);
        meta.xmp.creators = vec![creator; 16];
        assert!(serde_json::to_vec(&meta).unwrap().len() > MAX_METADATA_BYTES);

        let encoded = encode_metadata(meta).expect("oversized metadata should shrink to fit");
        assert!(encoded.len() <= MAX_METADATA_BYTES);
        let decoded: DocumentMetadata = serde_json::from_slice(&encoded).unwrap();
        assert!(decoded.valid());
        assert_eq!(decoded.info.title.as_deref(), Some("Readable Book"));
        assert!(!decoded.xmp.creators.is_empty());
    }

    #[test]
    fn rc36_cr249_017() {
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");

        let off1 = pdf.len();
        pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Metadata 2 0 R >>\nendobj\n");
        let xmp_old = "<x:xmpmeta><rdf:RDF><dc:title><rdf:Alt><rdf:li>Old Title</rdf:li></rdf:Alt></dc:title><prism:doi>10.1000/old</prism:doi></rdf:RDF></x:xmpmeta>";
        let off2 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp_old}\nendstream\nendobj\n",
                xmp_old.len()
            )
            .as_bytes(),
        );
        let xref1 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n0 3\n0000000000 65535 f \n{off1:010} 00000 n \n{off2:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n{xref1}\n%%EOF\n"
            )
            .as_bytes(),
        );

        let off1_new = pdf.len();
        pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Metadata 3 0 R >>\nendobj\n");
        let xmp_new = "<x:xmpmeta><rdf:RDF><dc:title><rdf:Alt><rdf:li>Updated Title</rdf:li></rdf:Alt></dc:title><prism:doi>10.1000/new</prism:doi></rdf:RDF></x:xmpmeta>";
        let off3 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "3 0 obj\n<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp_new}\nendstream\nendobj\n",
                xmp_new.len()
            )
            .as_bytes(),
        );
        let xref2 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n1 1\n{off1_new:010} 00000 n \n3 1\n{off3:010} 00000 n \ntrailer\n<< /Size 4 /Root 1 0 R /Prev {xref1} >>\nstartxref\n{xref2}\n%%EOF\n"
            )
            .as_bytes(),
        );

        let mut tmp = tempfile::tempfile().unwrap();
        tmp.write_all(&pdf).unwrap();
        let source = Source {
            file: &tmp,
            len: pdf.len() as u64,
            position: 0,
        };
        let (xmp, _) = read_xmp(source);
        assert_eq!(xmp.title.as_deref(), Some("Updated Title"));
        assert_eq!(xmp.doi.as_deref(), Some("10.1000/new"));
    }

    #[test]
    fn rc36_cr249_018() {
        assert_eq!(
            decode_xml_entities("A &amp; B &lt; &#x41; &#66; &bad&quot;"),
            "A & B < A B &bad\""
        );
        let amps = "&".repeat(200_000);
        let started = std::time::Instant::now();
        let decoded = decode_xml_entities(&amps);
        assert_eq!(decoded.len(), amps.len());
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn rc36_cr256_4952765942_xmp_stream_uses_length_when_title_contains_endstream_and_endobj() {
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let off1 = pdf.len();
        pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Metadata 2 0 R >>\nendobj\n");
        let xmp = "<x:xmpmeta><rdf:RDF><dc:title><rdf:Alt><rdf:li>About endstream and endobj</rdf:li></rdf:Alt></dc:title><prism:doi>10.1000/len</prism:doi></rdf:RDF></x:xmpmeta>";
        let off2 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream\nendobj\n",
                xmp.len()
            )
            .as_bytes(),
        );
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n0 3\n0000000000 65535 f \n{off1:010} 00000 n \n{off2:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let mut tmp = tempfile::tempfile().unwrap();
        tmp.write_all(&pdf).unwrap();
        let source = Source {
            file: &tmp,
            len: pdf.len() as u64,
            position: 0,
        };
        let (parsed, _) = read_active_catalog_xmp(source, 256 * 1024).expect("active xmp");
        assert_eq!(parsed.title.as_deref(), Some("About endstream and endobj"));
        assert_eq!(parsed.doi.as_deref(), Some("10.1000/len"));
    }

    #[test]
    fn rc36_cr256_4955906987_stream_length_ignores_strings_comments_and_nested_values() {
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let off1 = pdf.len();
        pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Metadata 2 0 R >>\nendobj\n");
        let xmp = "<x:xmpmeta><rdf:RDF><dc:title><rdf:Alt><rdf:li>Real Stream Title</rdf:li></rdf:Alt></dc:title><prism:doi>10.1000/real</prism:doi></rdf:RDF></x:xmpmeta>";
        let off2 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Metadata /Note (/Length 1 (nested \\) /Length 2)) /Nested << /Length 1 >> /Arr [/Length 1] % /Length 1\n/Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream\nendobj\n",
                xmp.len()
            )
            .as_bytes(),
        );
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n0 3\n0000000000 65535 f \n{off1:010} 00000 n \n{off2:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let mut tmp = tempfile::tempfile().unwrap();
        tmp.write_all(&pdf).unwrap();
        let source = Source {
            file: &tmp,
            len: pdf.len() as u64,
            position: 0,
        };
        let (parsed, _) = read_active_catalog_xmp(source, 256 * 1024).expect("active xmp");
        assert_eq!(parsed.title.as_deref(), Some("Real Stream Title"));
        assert_eq!(parsed.doi.as_deref(), Some("10.1000/real"));
    }

    #[test]
    fn rc36_cr256_4952765957_reads_active_xmp_when_catalog_uses_escaped_metadata_name() {
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let off1 = pdf.len();
        pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Meta#64ata 2 0 R >>\nendobj\n");
        let xmp = "<x:xmpmeta><rdf:RDF><dc:title><rdf:Alt><rdf:li>Escaped Name Title</rdf:li></rdf:Alt></dc:title></rdf:RDF></x:xmpmeta>";
        let off2 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream\nendobj\n",
                xmp.len()
            )
            .as_bytes(),
        );
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n0 3\n0000000000 65535 f \n{off1:010} 00000 n \n{off2:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let mut tmp = tempfile::tempfile().unwrap();
        tmp.write_all(&pdf).unwrap();
        let source = Source {
            file: &tmp,
            len: pdf.len() as u64,
            position: 0,
        };
        let (parsed, _) = read_active_catalog_xmp(source, 256 * 1024).expect("active xmp");
        assert_eq!(parsed.title.as_deref(), Some("Escaped Name Title"));
    }

    #[test]
    fn rc36_cr256_4952765967_decodes_numeric_xml_refs_with_leading_zeros_linearly() {
        assert_eq!(decode_xml_entities("&#00000000065;"), "A");
        assert_eq!(decode_xml_entities("&#x0000000000000042;"), "B");
        assert_eq!(
            decode_xml_entities("&#99999999999999999999;"),
            "&#99999999999999999999;"
        );
        assert_eq!(
            decode_xml_entities("&#; &#x; &#123&amp;"),
            "&#; &#x; &#123&"
        );
        let long_zeros = format!("&#{}65;", "0".repeat(100_000));
        let started = std::time::Instant::now();
        assert_eq!(decode_xml_entities(&long_zeros), "A");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn rc36_cr256_arch_1_encode_metadata_marks_shortened_identifier_fields() {
        let mut meta = DocumentMetadata::default();
        meta.info.title = Some("Short Title".into());
        // Pad subject and keywords so the serialized reply exceeds MAX_METADATA_BYTES
        // and places a DOI right across the 1024-byte cut boundary.
        let mut subject = "s".repeat(1010);
        subject.push_str(" 10.1000/clipped-suffix-rest");
        meta.info.subject = Some(subject);
        meta.info.keywords = Some("k".repeat(2000));
        meta.xmp.identifiers = vec![format!("{} 10.1000/clipped-id", "i".repeat(1010))];
        meta.xmp.doi = Some("10.1000/intact".into());
        meta.xmp.creators = (0..64)
            .map(|i| format!("Author {i} {}", "x".repeat(1200)))
            .collect();

        let encoded = encode_metadata(meta).expect("compacted reply");
        assert!(encoded.len() <= MAX_METADATA_BYTES);
        let decoded: DocumentMetadata = serde_json::from_slice(&encoded).unwrap();
        assert!(decoded.shortened.reply);
        assert!(decoded.shortened.info_subject);
        assert!(decoded.shortened.info_keywords);
        assert!(decoded.xmp.identifiers.is_empty());
        assert!(!decoded.shortened.xmp_identifiers);
        assert!(!decoded.shortened.xmp_doi);
        assert!(!decoded.shortened.xmp_isbn);
        assert_eq!(decoded.xmp.doi.as_deref(), Some("10.1000/intact"));
    }

    #[test]
    fn rc36_cr256_arch_2_uncheckable_page_reports_error_instead_of_no_text() {
        let crop = Rect {
            left: 0.0,
            bottom: 0.0,
            right: 612.0,
            top: 792.0,
        };
        assert_eq!(
            page_has_text_reply(None, |_| Ok(false)),
            Err(Failure::InvalidPage)
        );
        assert_eq!(
            page_has_text_reply(Some(crop), |_| Err(Failure::Text)),
            Err(Failure::Text)
        );
        assert_eq!(page_has_text_reply(Some(crop), |_| Ok(false)), Ok(vec![0]));
        assert_eq!(page_has_text_reply(Some(crop), |_| Ok(true)), Ok(vec![1]));
    }

    #[test]
    fn nrev_141_004_overlong_dc_identifier_is_discarded_while_intact_doi_survives() {
        let pad = "x".repeat(4084);
        let xml = format!(
            "<x:xmpmeta><rdf:RDF>\
             <dc:identifier><rdf:Bag>\
             <rdf:li>{pad} 10.1000/abc-rest</rdf:li>\
             <rdf:li>10.1000/intact</rdf:li>\
             </rdf:Bag></dc:identifier>\
             </rdf:RDF></x:xmpmeta>"
        );
        let (xmp, shortened) = parse_xmp(&xml);
        let meta = DocumentMetadata {
            info: InfoMetadata::default(),
            xmp,
            image_only: false,
            shortened,
        };
        let encoded = encode_metadata(meta).expect("small reply encodes");
        let decoded: DocumentMetadata = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(decoded.xmp.identifiers, vec!["10.1000/intact"]);
    }

    #[test]
    fn nrev_141_005_failed_or_truncated_char_count_cannot_yield_no_text() {
        assert_eq!(
            scan_visible_text_chars(-1, MAX_CHARS, |_| false),
            Err(Failure::Text)
        );
        assert_eq!(
            scan_visible_text_chars((MAX_CHARS + 1) as i32, MAX_CHARS, |_| false),
            Err(Failure::Text)
        );
        assert_eq!(
            scan_visible_text_chars((MAX_CHARS + 1) as i32, MAX_CHARS, |idx| idx == 4096),
            Ok(true)
        );
        assert_eq!(
            scan_visible_text_chars(4097, MAX_CHARS, |idx| idx == 4096),
            Ok(true)
        );
        assert_eq!(scan_visible_text_chars(0, MAX_CHARS, |_| false), Ok(false));
    }

    #[test]
    fn cr258_4964284344_compaction_drops_overlong_identifier_and_keeps_intact_doi() {
        let mut meta = DocumentMetadata::default();
        // Enough long creators to exceed MAX_METADATA_BYTES and trigger compaction.
        meta.xmp.creators = (0..90)
            .map(|i| format!("Author {i} {}", "a".repeat(900)))
            .collect();
        meta.xmp.identifiers = vec!["x".repeat(1100), "10.1000/intact".into()];

        let encoded = encode_metadata(meta).expect("compacted metadata");
        let decoded: DocumentMetadata = serde_json::from_slice(&encoded).expect("decode");
        assert!(decoded.shortened.reply, "reply must be marked shortened");
        assert!(
            decoded
                .xmp
                .identifiers
                .iter()
                .any(|id| id == "10.1000/intact"),
            "intact DOI must survive compaction: {:?}",
            decoded.xmp.identifiers
        );
        assert!(
            !decoded
                .xmp
                .identifiers
                .iter()
                .any(|id| id.starts_with("xxxx")),
            "overlong identifier must be dropped rather than clipped: {:?}",
            decoded.xmp.identifiers
        );
        assert!(
            !decoded.shortened.xmp_identifiers,
            "remaining intact identifiers must not be poisoned by xmp_identifiers=true"
        );
    }

    #[test]
    fn cr258_4964284361_catalog_string_containing_endobj_keeps_active_xmp() {
        let xmp = "<x:xmpmeta><rdf:RDF><prism:doi>10.1000/after-endobj-note</prism:doi></rdf:RDF></x:xmpmeta>";
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let o1 = pdf.len();
        pdf.extend_from_slice(
            b"1 0 obj\n<< /Type /Catalog /Note (contains endobj inside string) /Metadata 2 0 R >>\nendobj\n",
        );
        let o2 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream\nendobj\n",
                xmp.len()
            )
            .as_bytes(),
        );
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n0 3\n0000000000 65535 f \n{o1:010} 00000 n \n{o2:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );

        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, &pdf).unwrap();
        let source = Source {
            file: &file,
            len: pdf.len() as u64,
            position: 0,
        };
        let (parsed, _) = read_xmp(source);
        assert_eq!(
            parsed.doi.as_deref(),
            Some("10.1000/after-endobj-note"),
            "catalog /Note containing endobj must not hide /Metadata"
        );
    }

    #[test]
    fn cr261_4967621065_catalog_metadata_ignores_a_reference_inside_a_string() {
        let wrong = "<x:xmpmeta><rdf:RDF><prism:doi>10.1000/from-the-note</prism:doi></rdf:RDF></x:xmpmeta>";
        let right = "<x:xmpmeta><rdf:RDF><prism:doi>10.1000/from-the-catalog</prism:doi></rdf:RDF></x:xmpmeta>";
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let o1 = pdf.len();
        pdf.extend_from_slice(
            b"1 0 obj\n<< /Type /Catalog /Note (contains endobj /Metadata 3 0 R) /Metadata 2 0 R >>\nendobj\n",
        );
        let mut offsets = Vec::new();
        for (num, xmp) in [(2, right), (3, wrong)] {
            offsets.push(pdf.len());
            pdf.extend_from_slice(
                format!(
                    "{num} 0 obj\n<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream\nendobj\n",
                    xmp.len()
                )
                .as_bytes(),
            );
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n0 4\n0000000000 65535 f \n{o1:010} 00000 n \n{:010} 00000 n \n{:010} 00000 n \ntrailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                offsets[0], offsets[1]
            )
            .as_bytes(),
        );

        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, &pdf).unwrap();
        let source = Source {
            file: &file,
            len: pdf.len() as u64,
            position: 0,
        };
        let (parsed, _) = read_xmp(source);
        assert_eq!(
            parsed.doi.as_deref(),
            Some("10.1000/from-the-catalog"),
            "the catalogue's own /Metadata wins over one written inside a string"
        );
    }

    #[test]
    fn cr261_4975941299_catalog_metadata_survives_a_dictionary_inside_an_array() {
        let wrong = "<x:xmpmeta><rdf:RDF><prism:doi>10.1000/from-the-note</prism:doi></rdf:RDF></x:xmpmeta>";
        let right = "<x:xmpmeta><rdf:RDF><prism:doi>10.1000/from-the-catalog</prism:doi></rdf:RDF></x:xmpmeta>";
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let o1 = pdf.len();
        pdf.extend_from_slice(
            b"1 0 obj\n<< /Type /Catalog /Extra [<< /Note (>]) /Metadata 3 0 R >>] /Metadata 2 0 R >>\nendobj\n",
        );
        let mut offsets = Vec::new();
        for (num, xmp) in [(2, right), (3, wrong)] {
            offsets.push(pdf.len());
            pdf.extend_from_slice(
                format!(
                    "{num} 0 obj\n<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream\nendobj\n",
                    xmp.len()
                )
                .as_bytes(),
            );
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n0 4\n0000000000 65535 f \n{o1:010} 00000 n \n{:010} 00000 n \n{:010} 00000 n \ntrailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                offsets[0], offsets[1]
            )
            .as_bytes(),
        );

        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, &pdf).unwrap();
        let source = Source {
            file: &file,
            len: pdf.len() as u64,
            position: 0,
        };
        let (parsed, _) = read_xmp(source);
        assert_eq!(
            parsed.doi.as_deref(),
            Some("10.1000/from-the-catalog"),
            "a dictionary inside an array is skipped whole, strings and all"
        );
    }

    #[test]
    fn cr258_4964284377_xmp_stream_header_ignores_filter_and_stream_inside_strings() {
        let xmp = "<x:xmpmeta><rdf:RDF><prism:doi>10.1000/unfiltered-note</prism:doi></rdf:RDF></x:xmpmeta>";
        let mut pdf = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let o1 = pdf.len();
        pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Metadata 2 0 R >>\nendobj\n");
        let o2 = pdf.len();
        pdf.extend_from_slice(
            format!(
                "2 0 obj\n<< /Type /Metadata /Note (/Filter /FlateDecode downstream) /Subtype /XML /Length {} >>\nstream\n{xmp}\nendstream\nendobj\n",
                xmp.len()
            )
            .as_bytes(),
        );
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "xref\n0 3\n0000000000 65535 f \n{o1:010} 00000 n \n{o2:010} 00000 n \ntrailer\n<< /Size 3 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );

        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, &pdf).unwrap();
        let source = Source {
            file: &file,
            len: pdf.len() as u64,
            position: 0,
        };
        let (parsed, _) = read_xmp(source);
        assert_eq!(
            parsed.doi.as_deref(),
            Some("10.1000/unfiltered-note"),
            "strings containing /Filter or downstream must not break XMP stream header parsing"
        );
    }

    #[test]
    fn r4_app_pdf_names_and_tokens_do_not_end_a_metadata_object() {
        let packet = "<rdf:RDF>Rain</rdf:RDF>";
        for value in ["/endobject", "endobject", "/endobj"] {
            let pdf = format!(
                "2 0 obj\n<<>>\nstream\n{packet}\nendstream\nendobj\n\
                 2 0 obj\n<< /Note {value} >>\nstream\n{packet}\nendstream\nendobj"
            );
            assert_eq!(
                document_xmp_packet(&[(0, pdf.into_bytes())], 8192),
                Some(packet),
                "{value}"
            );
        }
    }

    #[test]
    fn r4_app_pdf_comments_and_strings_are_not_metadata() {
        let packet = "<rdf:RDF>Rain</rdf:RDF>";
        let other = "<rdf:RDF>Hail</rdf:RDF>";
        for extra in [
            format!("% {other}\n"),
            format!("3 0 obj\n<< /Note (({other})) >>\nendobj"),
        ] {
            let pdf = format!("2 0 obj\n<<>>\nstream\n{packet}\nendstream\nendobj\n{extra}");
            assert_eq!(
                document_xmp_packet(&[(0, pdf.into_bytes())], 8192),
                Some(packet)
            );
        }
    }

    #[test]
    fn r4_app_pdf_remembers_the_work_done_between_packets() {
        let packet = "<rdf:RDF>Rain</rdf:RDF>";
        let pdf = format!("<x:xmpmeta>{packet}\n").repeat(300);
        let len = pdf.len();
        XMP_SCAN.set(0);
        assert_eq!(
            document_xmp_packet(&[(0, pdf.into_bytes())], 8192),
            Some(packet)
        );
        assert!(XMP_SCAN.get() < len * 16, "{}", XMP_SCAN.get());
    }

    #[test]
    fn r2_app_long_dictionary() {
        let packet = "<x:xmpmeta><rdf:RDF></rdf:RDF></x:xmpmeta>";
        let pdf = format!(
            "2 0 obj\n<<>>\nstream\n{packet}\nendstream\nendobj\n2 0 obj\n<< /Note ({}) >>\nstream\n{packet}\nendstream\nendobj",
            "a".repeat(5000)
        );
        assert_eq!(
            document_xmp_packet(&[(0, pdf.into_bytes())], 8192),
            Some(packet)
        );
    }
    #[test]
    fn r2_app_object_number_in_a_string() {
        let packet = "<x:xmpmeta><rdf:RDF></rdf:RDF></x:xmpmeta>";
        let pdf = format!(
            "2 0 obj\n<<>>\nstream\n{packet}\nendstream\nendobj\n3 0 obj\n<< /Note (2 0 obj) >>\nendobj"
        );
        assert_eq!(
            document_xmp_packet(&[(0, pdf.into_bytes())], 8192),
            Some(packet)
        );
    }
    /// The DOI read from a PDF that lists its objects in a compressed stream, which the reader
    /// can't follow. `objects` are the metadata objects in file order; `None` is a compressed one.
    fn doi_without_a_plain_object_list(objects: &[(u32, Option<&str>)]) -> Option<String> {
        let mut pdf = b"%PDF-1.5\n1 0 obj\n<< /Type /Catalog /Metadata 2 0 R >>\nendobj\n".to_vec();
        for (number, doi) in objects {
            let (filter, data) = match doi {
                Some(doi) => (
                    "",
                    format!(
                        "<x:xmpmeta><rdf:RDF><prism:doi>{doi}</prism:doi></rdf:RDF></x:xmpmeta>"
                    ),
                ),
                None => (" /Filter /FlateDecode", "squeezed".to_owned()),
            };
            pdf.extend_from_slice(
                format!(
                    "{number} 0 obj\n<< /Type /Metadata /Subtype /XML{filter} /Length {} >>\nstream\n{data}\nendstream\nendobj\n",
                    data.len()
                )
                .as_bytes(),
            );
        }
        let xref = pdf.len();
        pdf.extend_from_slice(
            format!(
                "90 0 obj\n<< /Type /XRef /Size 91 /Root 1 0 R /Length 4 >>\nstream\n\0\0\0\0\nendstream\nendobj\nstartxref\n{xref}\n%%EOF\n"
            )
            .as_bytes(),
        );
        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, &pdf).unwrap();
        let source = Source {
            file: &file,
            len: pdf.len() as u64,
            position: 0,
        };
        read_xmp(source).0.doi
    }

    #[test]
    fn an_edited_pdf_gives_its_newest_details() {
        let (old, new) = (Some("10.1000/old"), Some("10.1000/new"));
        let read = doi_without_a_plain_object_list;
        assert_eq!(read(&[(2, old)]).as_deref(), old);
        assert_eq!(read(&[(2, old), (2, new)]).as_deref(), new);
        assert_eq!(read(&[(12, old), (2, old)]).as_deref(), old, "they agree");
    }

    #[test]
    fn details_that_may_not_be_the_document_s_are_left_out() {
        let (one, other) = (Some("10.1000/one"), Some("10.1000/other"));
        let read = doi_without_a_plain_object_list;
        assert_eq!(
            read(&[(2, one), (12, other)]),
            None,
            "a picture has details too"
        );
        assert_eq!(
            read(&[(2, one), (2, None)]),
            None,
            "the newest can't be read"
        );
    }

    #[test]
    fn desk_fix_all_agreeing_objects() {
        let one = Some("10.1000/one");
        assert_eq!(
            doi_without_a_plain_object_list(&[(2, one), (12, one), (2, None)]),
            None
        );
    }

    fn read_raw_doi(pdf: &[u8]) -> Option<String> {
        let mut file = tempfile::tempfile().unwrap();
        std::io::Write::write_all(&mut file, pdf).unwrap();
        read_xmp(Source {
            file: &file,
            len: pdf.len() as u64,
            position: 0,
        })
        .0
        .doi
    }
    const RDF: &str = "<rdf:RDF><prism:doi>10.1000/one</prism:doi></rdf:RDF>";

    #[test]
    fn r14_bad_metadata_header_cannot_revive_an_old_packet() {
        for body in ["stream \n", "stream\r", ""] {
            let pdf = format!(
                "2 0 obj\n{RDF}\nendobj\n3 0 obj\n<< /Type /Metadata >>\n{body}endstream\nendobj"
            );
            assert_eq!(read_raw_doi(pdf.as_bytes()), None);
        }
    }

    #[test]
    fn r15_a_cut_rewrite_cannot_revive_the_old_doi() {
        let window = 2 * 1024 * 1024;
        for padding in [0, 80_000] {
            let mut pdf = format!("2 0 obj\n{RDF}\nendobj\n").into_bytes();
            pdf.resize(2 * window, b' ');
            pdf.extend_from_slice(
                format!(
                    "2 0 obj\n<< /Type /Metadata /Length {} >>\nstream\n",
                    padding + RDF.len()
                )
                .as_bytes(),
            );
            pdf.resize(pdf.len() + padding, b' ');
            let tail = pdf.len();
            pdf.extend_from_slice(RDF.replace("one", "two").as_bytes());
            pdf.extend_from_slice(b"\nendstream\nendobj\n");
            pdf.resize(tail + window, b' ');
            let doi = read_raw_doi(&pdf);
            assert!(
                doi.is_none() || doi.as_deref() == Some("10.1000/two"),
                "{doi:?}"
            );
        }
    }

    #[test]
    fn r15_equal_length_text_is_harmless_when_the_object_is_confirmed() {
        let length = "4 0 obj\n3\nendobj";
        let data = "3 0 obj\n<< /Length 4 0 R >>\nstream\nabc\nendstream\nendobj";
        for pair in [format!("{length}\n{data}"), format!("{data}\n{length}")] {
            let pdf =
                format!("1 0 obj\n<< /Note ({length}) >>\nendobj\n2 0 obj\n{RDF}\nendobj\n{pair}");
            assert_eq!(read_raw_doi(pdf.as_bytes()).as_deref(), Some("10.1000/one"));
        }
    }

    #[test]
    fn r14_tail_inside_a_stream_keeps_document_details() {
        let window = 2 * 1024 * 1024;
        let mut pdf = format!("2 0 obj\n{RDF}\nendobj\n").into_bytes();
        pdf.resize(window + 10, b' ');
        pdf.extend_from_slice(b"3 0 obj\n<< /Length 1024 >>\nstream\n");
        let end = pdf.len() + 1024;
        pdf.resize(end - 100, b' ');
        pdf.extend_from_slice(b"stream << <rdf:RDF>wrong</rdf:RDF>");
        pdf.resize(end, b' ');
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
        pdf.resize(end - 110 + window, b' ');
        assert_eq!(read_raw_doi(&pdf).as_deref(), Some("10.1000/one"));
    }

    /// Most long PDFs have a picture where the last part that's read begins.
    #[test]
    fn r15_a_long_picture_across_the_edge_keeps_document_details() {
        let window = 2 * 1024 * 1024;
        for dict in ["<< /Length 90000 >>", "<< /Length 9 0 R >>"] {
            for before in [100, 80_000] {
                let mut pdf = format!("2 0 obj\n{RDF}\nendobj\n").into_bytes();
                pdf.resize(2 * window, b' ');
                pdf.extend_from_slice(format!("3 0 obj\n{dict}\nstream\n").as_bytes());
                let tail = pdf.len() + before;
                pdf.resize(pdf.len() + 90_000, b'.');
                pdf.extend_from_slice(b"\nendstream\nendobj\n9 0 obj\n90000\nendobj\n");
                pdf.resize(tail + window, b' ');
                assert_eq!(
                    read_raw_doi(&pdf).as_deref(),
                    Some("10.1000/one"),
                    "{dict} {before}"
                );
            }
        }
    }

    #[test]
    fn r14_fallback_checks_indirect_lengths_before_and_after_the_stream() {
        let stream = "3 0 obj\n<< /Length 4 0 R >>\nstream\nabc\nendstream\nendobj";
        let length = "4 0 obj\n+3\nendobj";
        for fake in [format!("({length})"), format!("{length}\n{length}")] {
            let pdf = format!("2 0 obj\n{RDF}\nendobj\n{stream}\n{fake}");
            assert_eq!(read_raw_doi(pdf.as_bytes()), None);
        }
        for pair in [format!("{length}\n{stream}"), format!("{stream}\n{length}")] {
            let pdf = format!("%PDF-1.5\n2 0 obj\n{RDF}\nendobj\n{pair}\n");
            assert_eq!(read_raw_doi(pdf.as_bytes()).as_deref(), Some("10.1000/one"));
            for bad in ["+1", "3 junk", "-3"] {
                assert_eq!(read_raw_doi(pdf.replace("+3", bad).as_bytes()), None);
            }
        }
    }

    #[test]
    fn r5_pdf_metadata_rewrites_allow_comments_in_the_object_header() {
        for header in [
            "2 % first\n0 obj",
            "2 0 % second 45 0\r\nobj",
            "2 % first\n0 % second\nobj",
        ] {
            let pdf = format!(
                "%PDF-1.5\n2 0 obj\n<< /Type /Metadata /Length {} >>\nstream\n{RDF}\nendstream\nendobj\n\
                 {header}\n<< /Type /Metadata /Filter /FlateDecode /Length 8 >>\nstream\nsqueezed\nendstream\nendobj",
                RDF.len()
            );
            assert_eq!(read_raw_doi(pdf.as_bytes()), None, "{header:?}");
        }
    }

    #[test]
    fn r5_pdf_omits_old_details_when_another_metadata_object_is_unreadable() {
        assert_eq!(
            doi_without_a_plain_object_list(&[(2, Some("10.1000/one")), (12, None)]),
            None
        );
    }

    #[test]
    fn r5_pdf_stream_data_cannot_end_the_stream_before_its_length() {
        let content = "BT (endstream 2 0 obj) Tj ET";
        let pdf = format!(
            "%PDF-1.5\n2 0 obj\n<< /Type /Metadata /Length {} >>\nstream\n{RDF}\nendstream\nendobj\n\
             3 0 obj\n<< /Length {} >>\nstream\n{content}\nendstream\nendobj",
            RDF.len(),
            content.len()
        );
        assert_eq!(read_raw_doi(pdf.as_bytes()).as_deref(), Some("10.1000/one"));
    }

    #[test]
    fn declared_stream_data_can_touch_its_end_marker() {
        let pdf = format!(
            "%PDF-1.5\n2 0 obj\n<< /Type /Metadata /Length {} >>\nstream\n{RDF}\nendstream\nendobj\n\
             3 0 obj\n<< /Length 1 >>\nstream\nAendstream\nendobj",
            RDF.len()
        );
        assert_eq!(read_raw_doi(pdf.as_bytes()).as_deref(), Some("10.1000/one"));
    }

    /// A whole number in a PDF may have a plus in front of it.
    #[test]
    fn a_stream_length_can_have_a_plus() {
        let pdf = format!(
            "%PDF-1.5\n2 0 obj\n<< /Type /Metadata /Length +{} >>\nstream\n{RDF}\nendstream\nendobj\n\
             3 0 obj\n<< /Length +1 >>\nstream\nA\nendstream\nendobj",
            RDF.len()
        );
        assert_eq!(read_raw_doi(pdf.as_bytes()).as_deref(), Some("10.1000/one"));

        // The length as an object of its own.
        let parts = [
            "1 0 obj\n<< /Type /Catalog /Metadata 2 0 R >>\nendobj\n".to_owned(),
            format!(
                "2 0 obj\n<< /Type /Metadata /Length 3 0 R >>\nstream\n{RDF}\nendstream\nendobj\n"
            ),
            format!("3 0 obj\n+{}\nendobj\n", RDF.len()),
        ];
        let (mut pdf, mut list) = ("%PDF-1.4\n".to_owned(), String::new());
        for part in parts {
            list += &format!("{:010} 00000 n \n", pdf.len());
            pdf += &part;
        }
        let at = pdf.len();
        pdf += &format!(
            "xref\n0 4\n0000000000 65535 f \n{list}trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{at}\n%%EOF\n"
        );
        assert_eq!(read_raw_doi(pdf.as_bytes()).as_deref(), Some("10.1000/one"));
        for odd in ["/Length + 1", "/Length ++1", "/Length -1"] {
            let dict = format!("<< {odd} >>");
            assert!(
                parse_stream_length(dict.as_bytes(), |_| None).is_err(),
                "{odd}"
            );
        }
    }

    #[test]
    fn r7c_cut_dictionary_does_not_hide_later_metadata() {
        let tail = format!("5 0 obj\n{RDF}\nendobj\n").into_bytes();
        let cut = b"3 0 obj\n<< /Type /Page /Resources <<".to_vec();
        let windows = [(0, cut.clone()), (8192, tail.clone())];
        assert_eq!(document_xmp_packet(&windows, 4096), Some(RDF));
        let stale = format!("3 0 obj\n{RDF}\nendobj\n3 0 obj\n<<").into_bytes();
        assert_eq!(document_xmp_packet(&[(0, stale), (8192, tail)], 4096), None);
        assert_eq!(document_xmp_packet(&[(0, cut)], 4096), None);
    }

    #[test]
    fn a_partial_stream_marker_does_not_discard_other_windows() {
        for first in [format!("2 0 obj\n{RDF}\nendobj\n"), String::new()] {
            let prefix = format!("{first}3 0 obj\n<< /Length 1 >>\nstream\nA\nendst");
            let tail = if first.is_empty() {
                format!("5 0 obj\n{RDF}\nendobj\n")
            } else {
                String::new()
            };
            let windows = vec![(0, prefix.into_bytes()), (8192, tail.into_bytes())];
            assert_eq!(document_xmp_packet(&windows, 4096), Some(RDF));
        }
        let first = format!(
            "2 0 obj\n{RDF}\nendobj\n2 0 obj\n<< /Type /Metadata /Length 1 >>\nstream\nA\nendst"
        );
        assert_eq!(
            document_xmp_packet(&[(0, first.into_bytes()), (8192, Vec::new())], 4096),
            None
        );
    }

    #[test]
    fn an_unresolved_stream_boundary_does_not_authorize_a_metadata_scan() {
        let pdf = format!(
            "%PDF-1.5\n2 0 obj\n{RDF}\nendobj\n\
             3 0 obj\n<< /Length 4 0 R >>\nstream\nBT (Plain text.) Tj ET\nendstream\nendobj"
        );
        assert_eq!(read_raw_doi(pdf.as_bytes()), None);
    }

    #[test]
    fn fallback_stream_markers_scan_each_comment_once() {
        let data = format!(
            "{}\nordinary text\nendstream\nendobj",
            "endstream % ".repeat(1000)
        );
        END_MARKER_SCAN.set(0);
        let (_, end) = stream_data_end(data.as_bytes(), None).unwrap();
        assert_eq!(&data[end..], "\nendobj");
        assert!(END_MARKER_SCAN.get() <= data.len() * 2);

        // The blank lines after the comment too.
        let data = format!(
            "{}\n{}ordinary text\nendstream\nendobj",
            "endstream % ".repeat(1000),
            " ".repeat(10_000)
        );
        END_MARKER_SCAN.set(0);
        let (_, end) = stream_data_end(data.as_bytes(), None).unwrap();
        assert_eq!(&data[end..], "\nendobj");
        assert!(END_MARKER_SCAN.get() <= data.len() * 2);
    }

    /// Nothing says which of the two is right.
    #[test]
    fn two_packets_that_differ_in_one_object_are_not_trusted() {
        let two = RDF.replace("one", "two");
        let stream = |body: &str| {
            format!(
                "%PDF-1.5\n2 0 obj\n<< /Type /Metadata /Length {} >>\nstream\n{body}\nendstream\nendobj\n",
                body.len()
            )
        };
        let plain = |body: &str| format!("%PDF-1.5\n2 0 obj\n{body}\nendobj\n");
        for both in [
            format!("{RDF}\n{two}"),
            format!("{RDF}\n{two}\n{two}"),
            format!("{RDF}\n{two}\n{RDF}"),
        ] {
            assert_eq!(read_raw_doi(stream(&both).as_bytes()), None, "{both}");
            assert_eq!(read_raw_doi(plain(&both).as_bytes()), None, "{both}");
            // A later version of the object settles it.
            let later = stream(&both) + &plain(&two);
            assert_eq!(
                read_raw_doi(later.as_bytes()).as_deref(),
                Some("10.1000/two")
            );
        }
        let same = format!("{RDF}\n{RDF}");
        for pdf in [stream(&same), plain(&same)] {
            assert_eq!(read_raw_doi(pdf.as_bytes()).as_deref(), Some("10.1000/one"));
        }
    }

    #[test]
    fn desk_fix_object_whitespace() {
        let pdf = format!("%PDF-1.5\n2 0 obj\n{RDF}\nendobj\n2\t0 obj\nsqueezed\nendobj");
        assert_eq!(read_raw_doi(pdf.as_bytes()), None);
    }
    #[test]
    fn desk_fix_disjoint_windows() {
        let n = 2 * 1024 * 1024;
        let mut pdf = vec![b' '; 3 * n];
        let (a, b) = RDF.split_at(9);
        pdf[n - a.len()..n].copy_from_slice(a.as_bytes());
        pdf[2 * n..2 * n + b.len()].copy_from_slice(b.as_bytes());
        assert_eq!(read_raw_doi(&pdf), None);
    }
    #[test]
    fn desk_fix_forward_rdf_scan() {
        let pdf = format!("<rdf:RDF>{}{}", " ".repeat(270_000), RDF.repeat(2000));
        assert_eq!(read_raw_doi(pdf.as_bytes()).as_deref(), Some("10.1000/one"));
    }
    #[test]
    fn find_pdf_dict_start_skips_comments() {
        let raw = b"1 0 obj\n% << fake >>\n<< /Type /Catalog /Metadata 2 0 R";
        let pos = find_pdf_dict_start(raw).unwrap();
        assert!(raw[pos..].starts_with(b"<< /Type /Catalog"));
        assert_eq!(
            find_top_level_dict_value(&raw[pos..], b"/Metadata"),
            Some(b"<< /Type /Catalog /Metadata ".len())
        );
    }
}
