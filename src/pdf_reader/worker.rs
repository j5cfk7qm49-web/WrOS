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
        let reply = if index >= count as u32 {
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
        label.retain(|c| !c.is_control());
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
