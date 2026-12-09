use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::kurbo::{BezPath, Point, Rect};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
    InterpreterSettings, SoftMask, interpret_page,
};
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use pdfium_render::prelude::*;
use std::env;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

fn bind_pdfium() -> Result<Pdfium, Box<dyn std::error::Error>> {
    let lib = env::var("PDFIUM_LIB").unwrap_or_else(|_| "libpdfium.so".to_string());
    let bindings = Pdfium::bind_to_library(Path::new(&lib))
        .map_err(|e| format!("failed to bind PDFium library at '{lib}' (set PDFIUM_LIB): {e}"))?;
    Ok(Pdfium::new(bindings))
}

struct ExtractResult {
    text: String,
    char_count: usize,
    box_count: usize,
    sample_box: Option<String>,
}

struct HayroTextDevice {
    out: String,
    last_pos: Option<Point>,
    last_font_size: f64,
    char_count: usize,
    box_count: usize,
    sample_box: Option<String>,
}

impl HayroTextDevice {
    fn new() -> Self {
        Self {
            out: String::new(),
            last_pos: None,
            last_font_size: 10.0,
            char_count: 0,
            box_count: 0,
            sample_box: None,
        }
    }
}

impl<'a> Device<'a> for HayroTextDevice {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<SoftMask<'a>>,
        _: hayro::hayro_interpret::BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(
        &mut self,
        glyph_run: &hayro::hayro_interpret::font::GlyphRun<'_, 'a>,
        props: DrawProps<'a>,
        _draw_mode: &DrawMode,
    ) {
        for g in glyph_run.glyphs() {
            let full_tf = props.transform * g.transform();
            let origin = full_tf * Point::ZERO;
            let coeffs = full_tf.as_coeffs();
            let scale = (coeffs[0] * coeffs[0] + coeffs[1] * coeffs[1])
                .sqrt()
                .max((coeffs[2] * coeffs[2] + coeffs[3] * coeffs[3]).sqrt());
            let font_size = if scale > 0.5 {
                scale
            } else {
                self.last_font_size
            };
            self.last_font_size = font_size;

            if let Some(prev) = self.last_pos {
                let dy = (origin.y - prev.y).abs();
                let dx = origin.x - prev.x;
                let same_vertical_col =
                    dx.abs() <= font_size * 0.35 && dy > font_size * 0.6 && dy <= font_size * 1.8;
                if dy > font_size * 0.6 && !same_vertical_col {
                    if !self.out.ends_with('\n') && !self.out.is_empty() {
                        self.out.push('\n');
                    }
                } else if dy <= font_size * 0.6
                    && dx > font_size * 0.85
                    && !self.out.ends_with(' ')
                    && !self.out.ends_with('\n')
                {
                    self.out.push(' ');
                }
            }
            self.last_pos = Some(origin);

            if let Some(bf) = g.as_unicode() {
                match bf {
                    BfString::Char(c) => {
                        self.out.push(c);
                        self.char_count += 1;
                    }
                    BfString::String(s) => {
                        self.char_count += s.chars().count();
                        self.out.push_str(&s);
                    }
                }
                self.box_count += 1;
                if self.sample_box.is_none() {
                    self.sample_box = Some(format!(
                        "origin=({:.2},{:.2}) scale={:.2}",
                        origin.x, origin.y, font_size
                    ));
                }
            }
        }
    }
}

fn extract_pdfium(
    pdfium: &Pdfium,
    path: &Path,
    use_chars: bool,
) -> Result<ExtractResult, Box<dyn std::error::Error>> {
    let doc = pdfium.load_pdf_from_file(path, None)?;
    let page = doc.pages().get(0)?;
    let text = page.text()?;
    let chars = text.chars();
    let all = if use_chars {
        chars.iter().filter_map(|c| c.unicode_char()).collect()
    } else {
        text.all()
    };
    let char_count = chars.len();
    let mut box_count = 0usize;
    let mut sample_box = None;
    for ch in chars.iter() {
        if let Ok(b) = ch.loose_bounds() {
            box_count += 1;
            if sample_box.is_none() {
                sample_box = Some(format!(
                    "({:.2},{:.2})-({:.2},{:.2})",
                    b.left().value,
                    b.bottom().value,
                    b.right().value,
                    b.top().value
                ));
            }
        }
    }
    Ok(ExtractResult {
        text: all,
        char_count,
        box_count,
        sample_box,
    })
}

fn extract_hayro(bytes: &[u8]) -> Result<ExtractResult, Box<dyn std::error::Error>> {
    let pdf =
        Pdf::new(Arc::new(bytes.to_vec())).map_err(|e| format!("hayro Pdf::new failed: {e:?}"))?;
    let page = pdf.pages().first().ok_or("no pages")?;
    let (w, h) = page.render_dimensions();
    let transform = page.initial_transform(true).to_kurbo();
    let target = Rect::new(0.0, 0.0, w as f64, h as f64);
    let cache = InterpreterCache::new();
    let settings = InterpreterSettings::default();
    let mut ctx = Context::new(transform, target, &cache, page.xref(), settings);
    let mut dev = HayroTextDevice::new();
    interpret_page(page, &mut ctx, &mut dev);
    Ok(ExtractResult {
        text: dev.out,
        char_count: dev.char_count,
        box_count: dev.box_count,
        sample_box: dev.sample_box,
    })
}

fn extract_pdf_oxide(path: &Path) -> Result<ExtractResult, Box<dyn std::error::Error>> {
    let doc = pdf_oxide::PdfDocument::open(path)?;
    let text = doc.extract_text(0)?;
    let chars = doc.extract_chars(0)?;
    let char_count = chars.len();
    let box_count = chars.len();
    let sample_box = chars.first().map(|c| {
        format!(
            "({:.2},{:.2},{:.2}x{:.2})",
            c.bbox.x, c.bbox.y, c.bbox.width, c.bbox.height
        )
    });
    Ok(ExtractResult {
        text,
        char_count,
        box_count,
        sample_box,
    })
}

struct RenderOut {
    width: u32,
    height: u32,
    bpp: u32,
    stride: usize,
    raw_bytes: Vec<u8>,
}

fn render_pdfium(
    pdfium: &Pdfium,
    path: &Path,
    target_width: u32,
    mode: &str,
) -> Result<RenderOut, Box<dyn std::error::Error>> {
    let doc = pdfium.load_pdf_from_file(path, None)?;
    let page = doc.pages().get(0)?;
    let cfg = match mode {
        "gray" => PdfRenderConfig::new()
            .set_target_width(target_width as i32)
            .set_format(PdfBitmapFormat::Gray)
            .use_grayscale_rendering(true),
        "rgba" => PdfRenderConfig::new()
            .set_target_width(target_width as i32)
            .set_format(PdfBitmapFormat::BGRA)
            .set_reverse_byte_order(true),
        _ => return Err(format!("unsupported pdfium mode: {mode}").into()),
    };
    let bitmap = page.render_with_config(&cfg)?;
    let width = bitmap.width() as u32;
    let height = bitmap.height() as u32;
    let raw_bytes = bitmap.as_raw_bytes();
    let stride = if height > 0 {
        raw_bytes.len() / height as usize
    } else {
        0
    };
    let bpp = if mode == "gray" { 1 } else { 4 };
    Ok(RenderOut {
        width,
        height,
        bpp,
        stride,
        raw_bytes,
    })
}

fn render_hayro(
    pdf_bytes: &[u8],
    target_width: u32,
    mode: &str,
) -> Result<RenderOut, Box<dyn std::error::Error>> {
    if mode != "rgba" {
        return Err("hayro only supports rgba output natively".into());
    }
    let pdf = Pdf::new(Arc::new(pdf_bytes.to_vec()))
        .map_err(|e| format!("hayro Pdf::new failed: {e:?}"))?;
    let page = pdf.pages().first().ok_or("no pages")?;
    let (w, _h) = page.render_dimensions();
    if w <= 0.0 {
        return Err(format!("invalid page width: {w}").into());
    }
    let scale = (target_width as f32 + 1e-3) / w;
    let cache = RenderCache::new();
    let interp = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let pixmap_settings = PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: WHITE,
    };
    let pixmap = hayro::render(page, &cache, &interp, &render_settings, &pixmap_settings);
    let width = pixmap.width() as u32;
    let height = pixmap.height() as u32;
    let raw_bytes = pixmap.data_as_u8_slice().to_vec();
    let stride = (width as usize) * 4;
    Ok(RenderOut {
        width,
        height,
        bpp: 4,
        stride,
        raw_bytes,
    })
}

fn write_render_output(out_path: &Path, r: &RenderOut) -> Result<(), Box<dyn std::error::Error>> {
    if out_path.as_os_str().is_empty() || out_path == Path::new("-") {
        return Ok(());
    }
    let mut f = fs::File::create(out_path)?;
    if r.bpp == 1 {
        write!(f, "P5\n{} {}\n255\n", r.width, r.height)?;
        let w = r.width as usize;
        for row in 0..(r.height as usize) {
            let start = row * r.stride;
            f.write_all(&r.raw_bytes[start..start + w])?;
        }
    } else {
        let row_bytes = (r.width as usize) * 4;
        if r.stride == row_bytes {
            f.write_all(&r.raw_bytes)?;
        } else {
            for row in 0..(r.height as usize) {
                let start = row * r.stride;
                f.write_all(&r.raw_bytes[start..start + row_bytes])?;
            }
        }
    }
    Ok(())
}

fn read_vm_hwm_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn cmd_smoke(pdf_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let pdfium = bind_pdfium()?;
    let doc = pdfium.load_pdf_from_file(pdf_path, None)?;
    let page = doc.pages().get(0)?;
    let text = page.text()?;
    let chars = text.chars();
    let box_count = chars.iter().filter(|c| c.loose_bounds().is_ok()).count();
    let first_box = chars.get(0).ok().and_then(|c| c.loose_bounds().ok());
    println!("pdf={}", pdf_path.display());
    println!(
        "chars={} boxes={} first_box={first_box:?}",
        chars.len(),
        box_count
    );
    Ok(())
}

fn cmd_probe_hyphens(pdf_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let pdfium = bind_pdfium()?;
    let doc = pdfium.load_pdf_from_file(pdf_path, None)?;
    let page = doc.pages().get(0)?;
    let text = page.text()?;
    let chars = text.chars();

    println!(
        "=== text.chars() (FPDFText_GetUnicode), len={} ===",
        chars.len()
    );
    for i in 0..chars.len() {
        if let Ok(ch) = chars.get(i) {
            let u = ch.unicode_char();
            if matches!(
                u,
                Some('\u{0002}') | Some('\u{FFFE}') | Some('\u{00AD}') | Some('-')
            ) {
                let prev = if i > 0 {
                    chars.get(i - 1).ok().and_then(|c| c.unicode_char())
                } else {
                    None
                };
                let next = if i + 1 < chars.len() {
                    chars.get(i + 1).ok().and_then(|c| c.unicode_char())
                } else {
                    None
                };
                let is_gen = ch.is_generated().ok();
                let is_hyph = ch.is_hyphen().ok();
                let bounds = ch.tight_bounds().ok().map(|b| {
                    format!(
                        "({:.1},{:.1})-({:.1},{:.1})",
                        b.left().value,
                        b.bottom().value,
                        b.right().value,
                        b.top().value
                    )
                });
                println!(
                    "  i={i} U+{:04X} prev={prev:?} next={next:?} is_generated={is_gen:?} is_hyphen={is_hyph:?} tight_bounds={bounds:?}",
                    u.map(|c| c as u32).unwrap_or(0)
                );
            }
        }
    }

    let b = pdfium.bindings();
    let path_str = pdf_path.to_str().ok_or("non-UTF-8 path")?;
    unsafe {
        let raw_doc = b.FPDF_LoadDocument(path_str, None);
        if raw_doc.is_null() {
            return Err("FPDF_LoadDocument failed".into());
        }
        let raw_page = b.FPDF_LoadPage(raw_doc, 0);
        let raw_text = b.FPDFText_LoadPage(raw_page);
        let count = b.FPDFText_CountChars(raw_text);
        let mut buf: Vec<u16> = vec![0u16; (count as usize) + 2];
        let written = b.FPDFText_GetText(raw_text, 0, count, buf.as_mut_ptr());
        let slice = if written > 0 {
            &buf[..(written as usize).saturating_sub(1)]
        } else {
            &[]
        };
        let via_get_text = String::from_utf16_lossy(slice);
        println!("=== raw FPDFText_GetText (count={count}, written={written}) ===");
        for (i, c) in via_get_text.chars().enumerate() {
            if matches!(c, '\u{0002}' | '\u{FFFE}' | '\u{00AD}' | '-') {
                println!("  i={i} U+{:04X}", c as u32);
            }
        }
        b.FPDFText_ClosePage(raw_text);
        b.FPDF_ClosePage(raw_page);
        b.FPDF_CloseDocument(raw_doc);
    }
    Ok(())
}

fn cmd_extract(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 3 {
        return Err("usage: pdf-bakeoff extract <pdfium|pdfium_chars|hayro|pdf_oxide> <pdf_path> <out_txt> [runs]".into());
    }
    let engine = &args[0];
    let pdf_path = Path::new(&args[1]);
    let out_txt = Path::new(&args[2]);
    let runs: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(5);

    let pdf_bytes = fs::read(pdf_path)?;
    let pdfium_inst = if engine == "pdfium" || engine == "pdfium_chars" {
        Some(bind_pdfium()?)
    } else {
        None
    };

    let run_once = || -> Result<ExtractResult, Box<dyn std::error::Error>> {
        match engine.as_str() {
            "pdfium" => extract_pdfium(pdfium_inst.as_ref().unwrap(), pdf_path, false),
            "pdfium_chars" => extract_pdfium(pdfium_inst.as_ref().unwrap(), pdf_path, true),
            "hayro" => extract_hayro(&pdf_bytes),
            "pdf_oxide" => extract_pdf_oxide(pdf_path),
            _ => Err(format!("unknown engine: {engine}").into()),
        }
    };

    let first = run_once()?;
    fs::write(out_txt, &first.text)?;

    let mut times_us = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        let _ = run_once()?;
        times_us.push(t0.elapsed().as_micros() as u64);
    }
    times_us.sort_unstable();
    let median_us = if times_us.is_empty() {
        0
    } else {
        times_us[times_us.len() / 2]
    };
    let peak_rss_kib = read_vm_hwm_kib().unwrap_or(0);

    println!(
        "{{\"engine\":\"{}\",\"median_us\":{},\"times_us\":{:?},\"peak_rss_kib\":{},\"char_count\":{},\"box_count\":{},\"sample_box\":{:?}}}",
        engine,
        median_us,
        times_us,
        peak_rss_kib,
        first.char_count,
        first.box_count,
        first.sample_box.unwrap_or_default()
    );
    Ok(())
}

fn cmd_render(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 5 {
        return Err("usage: pdf-bakeoff render <pdfium|hayro> <gray|rgba> <width> <pdf_path> <out_path> [runs]".into());
    }
    let engine = &args[0];
    let mode = &args[1];
    let target_width: u32 = args[2].parse()?;
    let pdf_path = Path::new(&args[3]);
    let out_path = Path::new(&args[4]);
    let runs: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(5);

    let pdf_bytes = fs::read(pdf_path)?;
    let pdfium_inst = if engine == "pdfium" {
        Some(bind_pdfium()?)
    } else {
        None
    };

    let run_once = || -> Result<RenderOut, Box<dyn std::error::Error>> {
        match engine.as_str() {
            "pdfium" => render_pdfium(pdfium_inst.as_ref().unwrap(), pdf_path, target_width, mode),
            "hayro" => render_hayro(&pdf_bytes, target_width, mode),
            _ => Err(format!("unknown engine: {engine}").into()),
        }
    };

    let (width, height, bpp, stride, buf_bytes, pixel_bytes) = {
        let first = run_once()?;
        write_render_output(out_path, &first)?;
        let pixel_bytes = (first.width as usize) * (first.height as usize) * (first.bpp as usize);
        (
            first.width,
            first.height,
            first.bpp,
            first.stride,
            first.raw_bytes.len(),
            pixel_bytes,
        )
    };

    let mut times_us = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        let _ = run_once()?;
        times_us.push(t0.elapsed().as_micros() as u64);
    }
    times_us.sort_unstable();
    let median_us = if times_us.is_empty() {
        0
    } else {
        times_us[times_us.len() / 2]
    };
    let peak_rss_kib = read_vm_hwm_kib().unwrap_or(0);

    println!(
        "{{\"engine\":\"{}\",\"mode\":\"{}\",\"width\":{},\"height\":{},\"bpp\":{},\"stride\":{},\"buf_bytes\":{},\"pixel_bytes\":{},\"median_us\":{},\"times_us\":{:?},\"peak_rss_kib\":{}}}",
        engine,
        mode,
        width,
        height,
        bpp,
        stride,
        buf_bytes,
        pixel_bytes,
        median_us,
        times_us,
        peak_rss_kib
    );
    Ok(())
}

fn cmd_measure_cli(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 3 || args[1] != "--" {
        return Err("usage: pdf-bakeoff measure-cli <runs> -- <program> [args...]".into());
    }
    let runs: usize = args[0].parse()?;
    let program = &args[2];
    let prog_args = &args[3..];

    let mut times_us = Vec::with_capacity(runs);
    let mut peak_rss_kib: u64 = 0;

    for _ in 0..runs {
        let t0 = Instant::now();
        let child = Command::new(program)
            .args(prog_args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let pid = child.id() as libc::pid_t;
        let mut status: libc::c_int = 0;
        let mut rusage: libc::rusage = unsafe { std::mem::zeroed() };
        loop {
            let rc = unsafe { libc::wait4(pid, &mut status, 0, &mut rusage) };
            if rc == -1 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err.into());
            }
            break;
        }
        let elapsed = t0.elapsed().as_micros() as u64;
        if !libc::WIFEXITED(status) || libc::WEXITSTATUS(status) != 0 {
            return Err(format!("child '{program}' failed with wait status {status}").into());
        }
        times_us.push(elapsed);
        if rusage.ru_maxrss > 0 {
            peak_rss_kib = peak_rss_kib.max(rusage.ru_maxrss as u64);
        }
    }

    times_us.sort_unstable();
    let median_us = if times_us.is_empty() {
        0
    } else {
        times_us[times_us.len() / 2]
    };

    println!(
        "{{\"median_us\":{},\"times_us\":{:?},\"peak_rss_kib\":{}}}",
        median_us, times_us, peak_rss_kib
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().collect();
    let Some(cmd) = args.get(1).map(|s| s.as_str()) else {
        eprintln!("usage: pdf-bakeoff <smoke|extract|render|probe-hyphens|measure-cli> ...");
        std::process::exit(2);
    };
    match cmd {
        "smoke" => {
            let path = args.get(2).ok_or("usage: pdf-bakeoff smoke <pdf_path>")?;
            cmd_smoke(Path::new(path))
        }
        "probe-hyphens" => {
            let path = args
                .get(2)
                .ok_or("usage: pdf-bakeoff probe-hyphens <pdf_path>")?;
            cmd_probe_hyphens(Path::new(path))
        }
        "extract" => cmd_extract(&args[2..]),
        "render" => cmd_render(&args[2..]),
        "measure-cli" => cmd_measure_cli(&args[2..]),
        other => Err(format!("unknown subcommand: {other}").into()),
    }
}
