//! One question at a time, until the app hangs up.

use crate::engine::{Cut, Engine};
use crate::protocol::{
    Ask, DRAW, FINE, LAY_OUT, MAX_NAME, MAX_PICTURE, MAX_SAYS, MAX_SOURCE, PICTURE, REFUSED,
    UNREADABLE, VERSION, read_words, write_words,
};
use crate::sandbox;
use std::fs::File;
use std::io::{self, BufWriter, Read, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

pub fn run() -> io::Result<()> {
    // The app's end of this pair is the only thing it may talk to.
    // SAFETY: standard input is open and nothing else in this process owns it.
    let mut pipe = unsafe { File::from_raw_fd(0) };
    let [version, parent] = read_words(&mut pipe)?;
    if version != VERSION {
        return Err(io::ErrorKind::InvalidData.into());
    }
    sandbox::limit(parent)?;
    let mut fonts = Vec::new();
    for dir in std::env::args_os().skip(1).map(PathBuf::from) {
        for entry in std::fs::read_dir(dir)?.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "ttf" || e == "otf") {
                fonts.push(std::fs::read(path)?);
            }
        }
    }
    // Typst works on this thread only, so none has to be started later.
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .use_current_thread()
        .build_global()
        .map_err(io::Error::other)?;
    let memory = File::open("/proc/self/statm")?;
    sandbox::confine()?;
    let mut engine = Engine::new(fonts);
    serve(&mut pipe, &mut engine, &memory)
}

fn serve(pipe: &mut File, engine: &mut Engine, memory: &File) -> io::Result<()> {
    loop {
        let ask: Ask = match read_words(pipe) {
            Ok(ask) => ask,
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(e) => return Err(e),
        };
        let [version, what, a, b, c, d, e] = ask;
        if version != VERSION {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let (went, answer) = match what {
            LAY_OUT => {
                let len = a as usize;
                if len > MAX_SOURCE {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let mut source = vec![0; len];
                pipe.read_exact(&mut source)?;
                let source = String::from_utf8(source)
                    .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
                match engine.lay_out(&source) {
                    Ok(laid) => (FINE, laid_out(&laid)),
                    Err(mut why) => {
                        let end = (0..=MAX_SAYS.min(why.len()))
                            .rev()
                            .find(|&i| why.is_char_boundary(i));
                        why.truncate(end.unwrap_or(0));
                        (UNREADABLE, why.into_bytes())
                    }
                }
            }
            DRAW => {
                // The two sides share a word: neither is over 4096.
                let cut = Cut {
                    page: a,
                    scale: f32::from_bits(b),
                    x: c,
                    y: d,
                    width: e >> 16,
                    height: e & 0xffff,
                };
                match engine.draw(cut) {
                    Some(pixels) => (FINE, pixels),
                    None => (REFUSED, Vec::new()),
                }
            }
            PICTURE => {
                let (name, len) = (a as usize, b as usize);
                if name > MAX_NAME || len > MAX_PICTURE {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let mut both = vec![0; name + len];
                pipe.read_exact(&mut both)?;
                let bytes = both.split_off(name);
                let name = String::from_utf8(both)
                    .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
                engine.take_picture(name, bytes);
                (FINE, Vec::new())
            }
            _ => return Err(io::ErrorKind::InvalidData.into()),
        };
        let mut out = BufWriter::new(&mut *pipe);
        let told = [VERSION, what, went, answer.len() as u32, kib(memory)];
        write_words(&mut out, &told)?;
        out.write_all(&answer)?;
        out.flush()?;
    }
}

fn laid_out(laid: &crate::engine::Laid) -> Vec<u8> {
    let mut words = vec![laid.pages.len() as u32];
    for page in &laid.pages {
        words.extend([page.width.to_bits(), page.height.to_bits(), page.number]);
    }
    words.push(laid.letters.len() as u32);
    words.extend(laid.letters.iter().flat_map(|l| l.words()));
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// What this process holds in memory.
fn kib(statm: &File) -> u32 {
    let mut bytes = [0; 128];
    let len = statm.read_at(&mut bytes, 0).unwrap_or(0);
    let pages = std::str::from_utf8(&bytes[..len])
        .ok()
        .and_then(|s| s.split(' ').nth(1)?.parse::<u32>().ok())
        .unwrap_or(0);
    pages.saturating_mul(4)
}
