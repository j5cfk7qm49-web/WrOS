//! Pictures in the text on the desk. The words of one stand in its line, and it
//! lies over the empty rows under them. `wros-page` reads the files, in a
//! process of its own.

use super::*;
use crate::display::FramePictures;
use crate::page_worker::{self, Ask, Cut, Press, Told};
use grimoire_core::clean::Side;
use grimoire_core::export::page::Held;
use grimoire_core::pictures;
use std::hash::{DefaultHasher, Hash, Hasher};
use wros_wayland::image::{Bitmap, Placement};

/// A picture never takes more rows than this, so there's room for the words.
const MOST_ROWS: u32 = 14;
/// How often the files are looked at again.
const LOOK: Duration = Duration::from_secs(1);
/// Pictures out of sight are kept while all together take no more than this.
const KEEP: usize = 2 * 1024 * 1024;
/// A picture with more dots than this shows as its words: a small laptop has no
/// room for it.
const MOST_DOTS: u64 = 24_000_000;

type Stamp = grimoire_core::sync::Stat;

/// What the files of the pictures say, as long as nobody changes them.
#[derive(Default)]
pub(super) struct Album(HashMap<String, (Stamp, Option<Held>)>);

impl Album {
    /// The picture a scene names, and where it is.
    pub(super) fn find(&mut self, root: &Path, file: &str) -> Option<(Held, PathBuf)> {
        let at = pictures::place(root, file)?;
        let stamp = Stamp::of(&at)?;
        let known = self.0.get(file).filter(|k| k.0 == stamp);
        let held = match known {
            Some((_, held)) => held.clone(),
            None => {
                let facts = match pictures::read(&at) {
                    Ok(picture) => Some(picture.facts),
                    // It can't be read now, and nothing is known about it.
                    Err(e) if e.chain().any(|e| e.is::<std::io::Error>()) => return None,
                    Err(_) => None,
                };
                let held = facts.filter(|f| f.dots() <= MOST_DOTS).map(|facts| {
                    let name = format!("{:016x}.{}", hash_of((file, stamp)), facts.kind.ext());
                    Held { name, facts }
                });
                self.0.insert(file.to_string(), (stamp, held.clone()));
                held
            }
        };
        Some((held?, at))
    }
}

/// A picture at the size it has on the screen.
type Sized = (String, u32, u32);

#[derive(Default)]
pub(crate) struct TextPictures {
    album: Album,
    looked: Option<Instant>,
    /// What the files that lines name were, the last time they were looked at.
    found: HashMap<String, Option<(Held, PathBuf)>>,
    /// The helper, while there is something for it to do.
    press: Option<Press>,
    helper: Option<bool>,
    retry_at: Option<Instant>,
    turn: u64,
    asked: Option<Sized>,
    failed: HashSet<String>,
    drawn: Vec<(Sized, Arc<Bitmap>)>,
    used: Vec<Sized>,
}

fn on_screen(held: &Held, columns: usize) -> (u32, u32) {
    let width = (columns as u32 * 8).max(8);
    let high = f64::from(MOST_ROWS * 16);
    let (w, h) = (f64::from(held.facts.width), f64::from(held.facts.height));
    let scale = (f64::from(width) / w).min(high / h).min(1.0);
    let whole = |side: f64| ((side * scale).round() as u32).max(1);
    (whole(w), whole(h))
}

impl TextPictures {
    pub(crate) fn busy(&self) -> bool {
        self.asked.is_some()
    }

    /// A new frame begins.
    pub(crate) fn begin(&mut self) {
        self.hear();
        let used = std::mem::take(&mut self.used);
        let mut room = KEEP;
        self.drawn.retain(|(what, bitmap)| {
            let (width, height) = bitmap.size();
            let takes = (width * height * 4) as usize;
            let fits = room >= takes;
            room = room.saturating_sub(takes);
            fits || used.contains(what)
        });
        if self.asked.is_none() {
            // It takes memory, and the next one starts soon enough.
            self.press = None;
        }
    }

    fn hear(&mut self) {
        while let Some(press) = &self.press {
            let told = match press.told.try_recv() {
                Ok(told) => told,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.try_again_later();
                    return;
                }
            };
            let Some((name, width, height)) = self.asked.clone() else {
                continue;
            };
            match told {
                Told::Laid(turn, _) if turn == self.turn => {
                    let cut = Cut {
                        page: 0,
                        scale: 1.0,
                        x: 0,
                        y: 0,
                        width,
                        height,
                    };
                    let cuts = vec![cut];
                    if !press.ask(Ask::Draw { turn, cuts }) {
                        self.try_again_later();
                    }
                }
                Told::Drawn(turn, drawn) if turn == self.turn => {
                    self.asked = None;
                    let bitmap = drawn.first().and_then(|(cut, rgba)| {
                        let mut bitmap = Bitmap::allocate(cut.width, cut.height)?;
                        bitmap.pixels_mut().copy_from_slice(rgba);
                        Some(Arc::new(bitmap))
                    });
                    match bitmap {
                        Some(bitmap) => self.drawn.insert(0, ((name, width, height), bitmap)),
                        None => _ = self.failed.insert(name),
                    }
                }
                Told::Unreadable(turn, _) if turn == self.turn => {
                    self.asked = None;
                    self.failed.insert(name);
                }
                Told::Gone(_) => self.try_again_later(),
                _ => {}
            }
        }
    }

    fn try_again_later(&mut self) {
        self.asked = None;
        self.press = None;
        self.retry_at = Some(Instant::now() + LOOK);
    }

    /// The picture a line names, if it can be shown.
    fn find(&mut self, root: &Path, file: &str) -> Option<(Held, PathBuf)> {
        let found = match self.found.get(file) {
            Some(found) => found.clone(),
            None => {
                let found = self.album.find(root, file);
                self.found.insert(file.to_string(), found.clone());
                found
            }
        };
        found.filter(|(held, _)| !self.failed.contains(&held.name))
    }

    fn ask_for(&mut self, what: Sized, at: PathBuf) {
        if self.asked.is_some() || self.retry_at.is_some_and(|at| at > Instant::now()) {
            return;
        }
        if self.press.is_none() {
            // White paper and black ink: the picture's own colours.
            self.press = Press::start(([255; 3], [0; 3])).ok();
        }
        let Some(press) = &self.press else {
            self.try_again_later();
            return;
        };
        self.turn += 1;
        let (name, w, h) = &what;
        if press.ask(Ask::LayOut {
            turn: self.turn,
            typst: format!(
                "#set page(width: {w}pt, height: {h}pt, margin: 0pt)\n\
                 #image(\"/{name}\", width: {w}pt, height: {h}pt)\n"
            ),
            pictures: vec![(name.clone(), at)],
        }) {
            self.asked = Some(what);
        } else {
            self.try_again_later();
        }
    }
}

impl App {
    /// Make room under the lines that are pictures. The page is laid out next.
    pub(crate) fn fit_pictures(&mut self, can_show: bool) {
        let all = &mut self.text_pictures;
        let mut rows = HashMap::new();
        if can_show && self.formatting && !self.linux_console {
            if all.looked.is_none_or(|at| at.elapsed() >= LOOK) {
                all.looked = Some(Instant::now());
                all.found.clear();
                if all.helper == Some(false) {
                    all.helper = None;
                }
            }
            let files = (self.editor.lines.iter())
                .filter(|l| l.contains("!["))
                .filter_map(|l| pictures::alone(Side::of(l).1))
                .map(|found| found.file);
            for file in files {
                if rows.contains_key(file) {
                    continue;
                }
                let helper = *all.helper.get_or_insert_with(page_worker::available);
                if let Some((held, _)) = all.find(&self.project.root, file).filter(|_| helper) {
                    let (_, high) = on_screen(&held, self.edit_width);
                    rows.insert(file.to_string(), high.div_ceil(16) as u16);
                }
            }
        }
        if rows != *self.editor.pictures {
            self.editor.pictures = Arc::new(rows);
            // The cursor may have been pushed out of sight.
            self.last_caret = None;
        }
    }

    /// The picture of `line`, whose first row is number `row` of the text.
    pub(crate) fn draw_picture(
        &mut self,
        out: &mut FramePictures,
        col: Rect,
        row: usize,
        line: usize,
    ) {
        // A box drawn on the same cells would be under it.
        if self.overlay != Overlay::None && !(self.bars_apart && self.box_over_the_desk()) {
            return;
        }
        let face = self.editor.face(line);
        let Some(file) = self.editor.picture_at(line, &face).map(str::to_string) else {
            return;
        };
        let all = &mut self.text_pictures;
        let Some((held, at)) = all.find(&self.project.root, &file) else {
            return;
        };
        let (width, height) = on_screen(&held, self.edit_width);
        let what = (held.name, width, height);
        let Some(bitmap) =
            (all.drawn.iter()).find_map(|(w, b)| (*w == what).then(|| Arc::clone(b)))
        else {
            all.ask_for(what, at);
            return;
        };
        let spare = (i32::from(col.width) * 8 - width as i32).max(0);
        let top = i32::from(col.y) + row as i32 - self.editor.scroll as i32;
        let left = i32::from(col.x) * 8 + spare / 2;
        out.push(Placement::tile(left, top * 16, col, bitmap));
        if !all.used.contains(&what) {
            all.used.push(what);
        }
    }
}

pub(super) fn hash_of(what: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
impl TextPictures {
    pub(crate) fn pending_reply(&mut self) {
        let (asks, _asked) = std::sync::mpsc::channel();
        let (tell, told) = std::sync::mpsc::channel();
        self.press = Some(Press::with(asks, told));
        self.asked = Some(("ink".into(), 1, 1));
        tell.send(Told::Gone("stopped".into())).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn r7_the_album_checks_replaced_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let mut album = Album::default();
        let file = "leaf.png";
        let path = dir.path().join(file);
        let png = include_bytes!("../../tests/fixtures/red-30x20.png");
        for good in [true, false] {
            let data = if good {
                png.to_vec()
            } else {
                vec![0; png.len()]
            };
            fs::write(&path, data).unwrap();
            fs::File::open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH)
                .unwrap();
            assert_eq!(album.find(dir.path(), file).is_some(), good);
            fs::rename(&path, path.with_extension(good.to_string())).unwrap();
        }
    }

    /// What can't be read now may be read at the next look. What was read and
    /// is no picture stays none until somebody changes it.
    #[test]
    fn the_album_asks_again_for_a_picture_it_couldnt_read() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let mut album = Album::default();
        let (shut, broken) = (dir.path().join("shut.png"), dir.path().join("broken.png"));
        let png = include_bytes!("../../tests/fixtures/red-30x20.png");
        fs::write(&shut, png).unwrap();
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
        fs::write(&broken, &png[..40]).unwrap();
        assert!(album.find(dir.path(), "shut.png").is_none());
        assert!(album.find(dir.path(), "broken.png").is_none());
        let known: Vec<_> = album.0.keys().collect();
        assert_eq!(known, ["broken.png"]);
    }

    #[test]
    fn r5_a_picture_stays_eligible_after_the_helper_exits() {
        let dir = tempfile::tempdir().unwrap();
        let file = "orchard.png";
        let at = dir.path().join(file);
        let held = Held {
            name: file.into(),
            facts: pictures::Facts {
                kind: pictures::Kind::Png,
                width: 1,
                height: 1,
                turn: 0,
            },
        };
        for sends_notice in [true, false] {
            let mut pictures = TextPictures::default();
            let (asks, asked) = std::sync::mpsc::channel();
            let (tell, told) = std::sync::mpsc::channel();
            pictures.press = Some(Press::with(asks, told));
            pictures
                .found
                .insert(file.into(), Some((held.clone(), at.clone())));
            pictures.ask_for((file.into(), 1, 1), at.clone());
            assert!(matches!(asked.try_recv(), Ok(Ask::LayOut { .. })));
            if sends_notice {
                tell.send(Told::Gone("stopped".into())).unwrap();
            }
            drop(tell);
            pictures.begin();
            assert!(!pictures.busy());
            assert!(pictures.find(dir.path(), file).is_some());
        }
    }
}
