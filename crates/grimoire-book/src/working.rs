//! The project's folder: what it holds, and making it hold what the book says.
//!
//! Every folder under `manuscript/` with scenes in it is one chapter. Every
//! other `.md` file (a character, a note, a dedication) is a page. Small files
//! that aren't prose go along as they are. What can't be read as text, a link
//! to somewhere else (a folder's too) and a sync program's own copies stay in
//! the folder and out of the book; [`Working::left`] names them.

use crate::doc::{Kind, Scene, State, Taken, Text, chapter};
use crate::{Book, fresh_id};
use anyhow::{Context, Result, bail};
use grimoire_core::book_copy::project_folder;
use grimoire_core::typst_text::{to_working, turn};
use grimoire_core::{project, sources, sync, titles::FOLDER_TITLE_FILE};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};

/// One file of prose.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Page {
    pub details: Scene,
    /// Its words as Typst.
    pub typst: String,
}

/// A folder of scenes, in the order of their names.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Folder {
    pub place: String,
    pub scenes: Vec<Page>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Working {
    pub folders: Vec<Folder>,
    /// By file, from the project's folder.
    pub pages: BTreeMap<String, Page>,
    pub files: BTreeMap<String, String>,
    /// What isn't in the book, and why.
    pub left: Vec<(String, String)>,
}

/// The folders of pages, beside `manuscript/`.
const PAGES: [&str; 7] = [
    "characters",
    "places",
    "front-matter",
    "back-matter",
    "notes",
    "research",
    "template-sheets",
];

/// The files that aren't prose: what the project is called, its words, its
/// sources, story facts, pins and days.
const FILES: [&str; 6] = [
    "project.toml",
    "Project-Format.md",
    "dictionary.txt",
    sources::FILENAME,
    ".grimoire/days.txt",
    ".grimoire/progress.toml",
];
/// And everything in here.
const DESK: &str = ".grimoire/writingdeck";

/// Why something behind a link isn't in the book.
const LINK: &str = "a link to somewhere else";

/// The biggest file that goes along as it is.
const SMALL: u64 = 1024 * 1024;
/// And of those in `DESK`, where the app lets some be as big as this.
const LARGE: u64 = grimoire_core::statefile::LARGE_MAX_BYTES as u64;
/// The biggest list of sources: as big as the app lets it be.
const SOURCES: u64 = 4 * 1024 * 1024;

/// Reads the folder again and again, and only the files that changed.
#[derive(Default)]
pub struct Reader {
    root: PathBuf,
    known: HashMap<String, (sync::Stat, Page)>,
}

impl Page {
    /// A file as it is on the disk.
    pub fn of(file: &str, raw: &str) -> Page {
        let ends = raw.matches('\n').count();
        let crlf = ends > 0 && raw.matches("\r\n").count() == ends;
        let raw = if crlf {
            raw.replace("\r\n", "\n")
        } else {
            raw.to_string()
        };
        let body = project::split_frontmatter(&raw).1;
        let head = &raw[..raw.len() - body.len()];
        Page {
            details: Scene {
                file: file.to_string(),
                front: (!head.is_empty()).then(|| head.to_string()),
                crlf,
            },
            typst: turn(&body).typst,
        }
    }

    /// The file it is.
    pub fn raw(&self) -> String {
        let head = self.details.front.as_deref().unwrap_or_default();
        let raw = format!("{head}{}", to_working(&self.typst));
        if self.details.crlf {
            raw.replace('\n', "\r\n")
        } else {
            raw
        }
    }
}

pub(crate) fn mark_of(bytes: &[u8]) -> String {
    Sha256::digest(bytes)[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Reader {
    /// What the project's folder holds now.
    pub fn read(&mut self, root: &Path) -> Result<Working> {
        let absolute = std::path::absolute(root)?;
        if self.root != absolute {
            self.known.clear();
            self.root = absolute;
        }
        let mut out = Working::default();
        self.chapters(root, "manuscript", &mut out)?;
        for dir in PAGES {
            self.pages(root, dir, &mut out)?;
        }
        small_files(root, &mut out)?;
        if !root.is_dir() {
            bail!("The project folder is missing.");
        }
        if !self.known.is_empty() {
            let current = out.prose();
            self.known.retain(|at, _| current.contains_key(at));
        }
        Ok(out)
    }

    fn chapters(&mut self, root: &Path, place: &str, out: &mut Working) -> Result<()> {
        let mut scenes = Vec::new();
        let mut inside = false;
        for (name, dir) in names(root, place, out)? {
            let at = format!("{place}/{name}");
            if dir {
                inside = true;
                self.chapters(root, &at, out)?;
            } else if name.ends_with(".md") {
                scenes.extend(self.page(root, &at, &name, out)?);
            } else if name == FOLDER_TITLE_FILE && place != "manuscript" {
                read_small_file(root, &at, out)?;
            }
        }
        if !scenes.is_empty() || !inside {
            out.folders.push(Folder {
                place: place.to_string(),
                scenes,
            });
        }
        Ok(())
    }

    fn pages(&mut self, root: &Path, place: &str, out: &mut Working) -> Result<()> {
        for (name, dir) in names(root, place, out)? {
            let at = format!("{place}/{name}");
            if dir {
                self.pages(root, &at, out)?;
            } else if name.ends_with(".md")
                && let Some(page) = self.page(root, &at, &name, out)?
            {
                out.pages.insert(at, page);
            }
        }
        Ok(())
    }

    fn page(
        &mut self,
        root: &Path,
        at: &str,
        name: &str,
        out: &mut Working,
    ) -> Result<Option<Page>> {
        let path = root.join(at);
        if sync::is_conflict_copy(&path) {
            out.left
                .push((at.into(), "another version of a scene, not settled".into()));
            return Ok(None);
        }
        let at_path = Path::new(at);
        let (_held, parent) = project_folder(root, at_path.parent().context("missing folder")?)?;
        let path = parent.join(name);
        let stat = sync::settled(sync::Stat::of(&path));
        if let Some(stat) = stat
            && let Some((_, page)) = self.known.get(at).filter(|k| k.0 == stat)
        {
            return Ok(Some(page.clone()));
        }
        // A pipe that took its place since would be waited for.
        let bytes = match sync::probe(&path) {
            sync::Probe::Bytes(bytes) => Ok(bytes),
            sync::Probe::Missing => Err(ErrorKind::NotFound.into()),
            sync::Probe::Unreadable(e) => Err(e),
        };
        let bytes = bytes.with_context(|| format!("reading {at}"))?;
        let Ok(raw) = String::from_utf8(bytes) else {
            out.left.push((at.into(), "not text in UTF-8".into()));
            return Ok(None);
        };
        let page = Page::of(name, &raw);
        if let Some(stat) = stat {
            self.known.insert(at.into(), (stat, page.clone()));
        }
        Ok(Some(page))
    }
}

/// The names in a folder, and whether each is a folder. Links are never
/// followed: what they lead to isn't the project's.
fn names(root: &Path, place: &str, out: &mut Working) -> Result<Vec<(String, bool)>> {
    if is_link(&root.join(place)) {
        if place == "manuscript" {
            // Without it every chapter would count as deleted.
            bail!("the manuscript folder is {LINK}. Put the folder itself in its place");
        }
        out.left.push((place.into(), LINK.into()));
        return Ok(Vec::new());
    }
    #[cfg(test)]
    if place == "notes" {
        tests::BEFORE_NOTES.with(|hook| {
            if let Some(run) = hook.take() {
                run(root);
            }
        });
    }
    let list =
        match project_folder(root, Path::new(place)).and_then(|(_held, dir)| fs::read_dir(dir)) {
            Ok(list) => list,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e).with_context(|| format!("reading {place}")),
        };
    let mut all = Vec::new();
    for entry in list {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            let name = entry.file_name().to_string_lossy().into_owned();
            let why = "its name isn't text".to_string();
            out.left.push((format!("{place}/{name}"), why));
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            out.left.push((format!("{place}/{name}"), LINK.into()));
            continue;
        }
        if !kind.is_dir() && !kind.is_file() {
            // A pipe or the like: whoever reads one may wait for ever.
            if name.ends_with(".md") {
                let why = "isn't an ordinary file".to_string();
                out.left.push((format!("{place}/{name}"), why));
            }
            continue;
        }
        all.push((name, kind.is_dir()));
    }
    all.sort_by(|a, b| in_order(&a.0, &b.0));
    Ok(all)
}

/// Two places in the order that the outline has them.
pub(crate) fn in_order(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.split('/'), b.split('/'));
    loop {
        let (x, y) = match (a.next(), b.next()) {
            (Some(x), Some(y)) => (x, y),
            (x, y) => return x.cmp(&y),
        };
        let order = project::order_names(x, y).then_with(|| x.cmp(y));
        if order.is_ne() {
            return order;
        }
    }
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_symlink())
}

/// Could [`Reader`] have found this file? A book from elsewhere may name any.
pub fn is_file_of_a_project(at: &str) -> bool {
    if let Some(rest) = at.strip_prefix(DESK).and_then(|r| r.strip_prefix('/')) {
        return !rest.split('/').any(|p| matches!(p, "" | "." | ".."));
    }
    let top = at.split('/').next().unwrap_or_default();
    FILES.contains(&at)
        || (top == "manuscript"
            && at.matches('/').count() > 1
            && at.rsplit('/').next() == Some(FOLDER_TITLE_FILE)
            && is_visible(at))
        || (at.contains('/') && at.ends_with(".md") && is_visible(at))
            && (top == "manuscript" || PAGES.contains(&top))
}

/// Could it have found this folder of a chapter?
pub(crate) fn is_chapter_of_a_project(at: &str) -> bool {
    at.starts_with("manuscript/") && is_visible(at)
}

/// No hidden name in it, and none that leads elsewhere.
fn is_visible(at: &str) -> bool {
    !at.split('/').any(|p| p.is_empty() || p.starts_with('.'))
}

fn small_files(root: &Path, out: &mut Working) -> Result<()> {
    fn walk(root: &Path, at: &str, out: &mut Working) -> Result<()> {
        let path = root.join(at);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                return Ok(());
            }
            // One that can't be looked at just now isn't gone.
            Err(e) => return Err(e).with_context(|| format!("reading {at}")),
        };
        if meta.is_dir() {
            let (_held, dir) = project_folder(root, Path::new(at))?;
            for entry in fs::read_dir(dir)? {
                if let Ok(name) = entry?.file_name().into_string() {
                    walk(root, &format!("{at}/{name}"), out)?;
                }
            }
            return Ok(());
        }
        if meta.is_symlink() {
            out.left.push((at.into(), LINK.into()));
            return Ok(());
        }
        let skip = |end: &str| at.ends_with(end);
        if !meta.is_file() || skip(".lock") || skip(".tmp") || grimoire_core::atomic::is_temp(&path)
        {
            return Ok(());
        }
        read_small_file(root, at, out)
    }
    let mut links: Vec<&str> = Vec::new();
    for at in FILES.into_iter().chain([DESK]) {
        let mut above = at.match_indices('/').map(|(i, _)| &at[..i]);
        let Some(link) = above.find(|dir| is_link(&root.join(dir))) else {
            walk(root, at, out)?;
            continue;
        };
        match fs::metadata(root.join(link)) {
            // As above: one that can't be looked at just now isn't gone.
            Err(e) if e.kind() != ErrorKind::NotFound => {
                return Err(e).with_context(|| format!("reading {link}"));
            }
            _ if links.contains(&link) => {}
            _ => links.push(link),
        }
    }
    for link in links {
        out.left.push((link.into(), LINK.into()));
    }
    Ok(())
}

fn read_small_file(root: &Path, at: &str, out: &mut Working) -> Result<()> {
    let most = if at == sources::FILENAME {
        SOURCES
    } else if Path::new(at).starts_with(DESK) {
        LARGE
    } else {
        SMALL
    };
    #[cfg(test)]
    tests::BEFORE_SMALL.with(|hook| {
        if let Some(run) = hook.take() {
            run(&root.join(at));
        }
    });
    let relative = Path::new(at);
    let (_held, dir) = project_folder(root, relative.parent().context("missing folder")?)?;
    let path = dir.join(relative.file_name().context("missing name")?);
    let file = grimoire_core::book_copy::open_regular(&path)?;
    let mut bytes = Vec::with_capacity(file.metadata()?.len().min(most) as usize);
    file.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        out.left.push((at.into(), "too big for the book".into()));
    } else if let Ok(text) = String::from_utf8(bytes) {
        out.files.insert(at.into(), text);
    } else {
        out.left.push((at.into(), "not text".into()));
    }
    Ok(())
}

/// What a scene's or a page's file has besides its words. One that nobody
/// described still gets a file.
pub(crate) fn details(state: &State, id: &str) -> Scene {
    state.scenes.get(id).cloned().unwrap_or_else(|| Scene {
        file: format!("99-Found-{}.md", in_a_name(id)),
        ..Scene::default()
    })
}

/// Anybody can type an ID in Typst. As it is, it could name another folder.
fn in_a_name(id: &str) -> String {
    let sign = |c: char| {
        if c.is_ascii_alphanumeric() || c == '_' {
            c
        } else {
            '-'
        }
    };
    id.chars().take(40).map(sign).collect()
}

/// What a project's folder holds when the book says `state`.
pub fn working(state: &State) -> Working {
    let mut out = Working {
        files: state.files.clone(),
        ..Working::default()
    };
    let page = |id: &str, typst: &str| Page {
        details: details(state, id),
        typst: typst.to_string(),
    };
    for (id, t) in state.texts.iter().filter(|(_, t)| !t.gone) {
        match t.kind {
            Kind::Page => {
                out.pages.insert(t.place.clone(), page(id, t.page()));
            }
            Kind::Chapter => {
                let (stray, scenes) = t.scenes();
                let mut scenes: Vec<Page> = scenes.into_iter().map(|(id, w)| page(id, w)).collect();
                if !stray.is_empty() {
                    // Words that stood there before can have the name by now.
                    let mut found = page(id, stray);
                    let stem = found.details.file.trim_end_matches(".md").to_string();
                    let taken = |file: &str| {
                        let file = file.to_lowercase();
                        scenes.iter().any(|s| s.details.file.to_lowercase() == file)
                    };
                    let mut n = 1;
                    while taken(&found.details.file) {
                        n += 1;
                        found.details.file = format!("{stem}-{n}.md");
                    }
                    scenes.push(found);
                }
                scenes.sort_by(|a, b| in_order(&a.details.file, &b.details.file));
                out.folders.push(Folder {
                    place: t.place.clone(),
                    scenes,
                });
            }
        }
    }
    out.folders.sort_by(|a, b| in_order(&a.place, &b.place));
    out
}

impl Working {
    /// Every file of it, by its place in the project's folder.
    pub fn prose(&self) -> BTreeMap<String, &Page> {
        let scenes = self.folders.iter().flat_map(|f| {
            let place = |p: &Page| format!("{}/{}", f.place, p.details.file);
            f.scenes.iter().map(move |p| (place(p), p))
        });
        scenes
            .chain(self.pages.iter().map(|(at, p)| (at.clone(), p)))
            .collect()
    }

    /// The words, in the order of the project: for telling whether two hold
    /// the same ones.
    pub fn words(&self) -> Vec<String> {
        self.prose()
            .values()
            .flat_map(|p| {
                to_working(&p.typst)
                    .split_whitespace()
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

/// What the book knew, to find it again in the folder.
struct Known {
    /// Each scene: its ID, its file, its words, and the chapter it's in.
    scenes: Vec<(String, String, String, String)>,
    /// Each page: its ID, its file, its words.
    pages: Vec<(String, String, String)>,
    /// Each chapter: its ID and its folder.
    chapters: Vec<(String, String)>,
    /// What was deleted: is it a page, its place, and its ID.
    gone: HashMap<(bool, String), String>,
}

impl Known {
    fn of(state: &State) -> Known {
        let mut out = Known {
            scenes: Vec::new(),
            pages: Vec::new(),
            chapters: Vec::new(),
            gone: HashMap::new(),
        };
        for (id, t) in &state.texts {
            if t.gone {
                // Of two in one place, every device takes the same.
                let place = (t.kind == Kind::Page, t.place.clone());
                out.gone.entry(place).or_insert_with(|| id.clone());
                continue;
            }
            if t.kind == Kind::Page {
                let page = (id.clone(), t.place.clone(), t.page().to_string());
                out.pages.push(page);
                continue;
            }
            out.chapters.push((id.clone(), t.place.clone()));
            for (scene, words) in t.scenes().1 {
                let file = state.scenes.get(scene).map_or("", |s| s.file.as_str());
                let place = format!("{}/{file}", t.place);
                let scene = (scene.to_string(), place, words.to_string(), id.clone());
                out.scenes.push(scene);
            }
        }
        out
    }

    /// The ID of a text the book doesn't have now. One that is back in its old
    /// place is the same text again: two devices that both put it back would
    /// have two of it otherwise.
    fn id_at(&self, kind: Kind, place: &str) -> String {
        let place = (kind == Kind::Page, place.to_string());
        self.gone.get(&place).cloned().unwrap_or_else(fresh_id)
    }

    /// The ID of every scene in the folder: one that moved or was renamed
    /// keeps its own.
    fn find_scenes(&self, now: &Working) -> Vec<Vec<String>> {
        let old: Vec<(&str, &str)> = self.scenes.iter().map(|s| (&*s.1, &*s.2)).collect();
        let places: Vec<String> = now
            .folders
            .iter()
            .flat_map(|f| {
                f.scenes
                    .iter()
                    .map(move |p| format!("{}/{}", f.place, p.details.file))
            })
            .collect();
        let words = now.folders.iter().flat_map(|f| &f.scenes);
        let new: Vec<(&str, &str)> = places
            .iter()
            .zip(words)
            .map(|(at, p)| (at.as_str(), p.typst.as_str()))
            .collect();
        let mut ids = pair(&old, &new)
            .into_iter()
            .map(|m| m.map_or_else(fresh_id, |o| self.scenes[o].0.clone()));
        now.folders
            .iter()
            .map(|f| ids.by_ref().take(f.scenes.len()).collect())
            .collect()
    }

    fn find_pages(&self, now: &Working) -> Vec<String> {
        let old: Vec<(&str, &str)> = self.pages.iter().map(|p| (&*p.1, &*p.2)).collect();
        let new: Vec<(&str, &str)> = now.pages.iter().map(|(at, p)| (&**at, &*p.typst)).collect();
        let found = pair(&old, &new).into_iter().zip(&new);
        found
            .map(|(m, (at, _))| match m {
                Some(o) => self.pages[o].0.clone(),
                None => self.id_at(Kind::Page, at),
            })
            .collect()
    }

    /// A folder is the chapter that most of its scenes were in.
    fn find_chapters(&self, now: &Working, scenes: &[Vec<String>]) -> Vec<String> {
        let home: HashMap<&str, &str> = self.scenes.iter().map(|s| (&*s.0, &*s.3)).collect();
        // How many scenes, in the same place, which folder, which chapter.
        let mut votes: Vec<(usize, bool, usize, &str)> = Vec::new();
        for (f, folder) in now.folders.iter().enumerate() {
            let mut count: HashMap<&str, usize> = HashMap::new();
            for s in &scenes[f] {
                if let Some(id) = home.get(s.as_str()) {
                    *count.entry(id).or_default() += 1;
                }
            }
            for (id, place) in &self.chapters {
                let same = *place == folder.place;
                let n = count.get(id.as_str()).copied().unwrap_or_default();
                if n > 0 || same {
                    votes.push((n, same, f, id));
                }
            }
        }
        votes.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)).then(a.2.cmp(&b.2)));
        let mut out = vec![String::new(); now.folders.len()];
        let mut used: HashSet<&str> = HashSet::new();
        for (_, _, f, id) in votes {
            if out[f].is_empty() && used.insert(id) {
                out[f] = id.to_string();
            }
        }
        for (id, folder) in out.iter_mut().zip(&now.folders) {
            if id.is_empty() {
                *id = self.id_at(Kind::Chapter, &folder.place);
            }
        }
        out
    }
}

/// Which of `old` each of `new` is, by place and words: the same in both, then
/// the same words elsewhere, then the same place, then most of the words.
fn pair(old: &[(&str, &str)], new: &[(&str, &str)]) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = vec![None; new.len()];
    let mut used = vec![false; old.len()];
    let mut by_place: HashMap<&str, usize> = HashMap::new();
    let mut by_words: HashMap<&str, Vec<usize>> = HashMap::new();
    for (o, (place, words)) in old.iter().enumerate() {
        by_place.insert(place, o);
        if !words.trim().is_empty() {
            by_words.entry(words).or_default().push(o);
        }
    }
    for turn in 0..4 {
        for (n, (place, words)) in new.iter().enumerate() {
            if out[n].is_some() {
                continue;
            }
            let there = by_place.get(place).copied().filter(|&o| !used[o]);
            let found = match turn {
                0 => there.filter(|&o| old[o].1 == *words),
                1 => by_words
                    .get(words)
                    .and_then(|all| all.iter().copied().find(|&o| !used[o])),
                2 => there,
                _ => (0..old.len())
                    .find(|&o| !used[o] && grimoire_core::alike::same_scene(old[o].1, words)),
            };
            if let Some(o) = found {
                out[n] = Some(o);
                used[o] = true;
            }
        }
    }
    out
}

impl Book {
    /// What the project's folder should hold.
    pub fn working(&self) -> Working {
        working(&self.state())
    }

    /// Take in what the project's folder says now. With `files`, the small
    /// files too: they change at every turn, and the book remembers each one.
    pub fn take_in(&mut self, now: &Working, files: bool) -> Result<Taken> {
        let was = self.state();
        let known = Known::of(&was);
        let scenes = known.find_scenes(now);
        let chapters = known.find_chapters(now, &scenes);
        let pages = known.find_pages(now);
        let mut want: Vec<(String, String)> = Vec::new();
        let mut changed: HashSet<String> = HashSet::new();
        for ((folder, id), scenes) in now.folders.iter().zip(&chapters).zip(&scenes) {
            let mut new = self.place(id, Kind::Chapter, &folder.place, false)?;
            for (page, scene) in folder.scenes.iter().zip(scenes) {
                new |= self.describe(scene, &page.details)?;
            }
            let parts = scenes.iter().zip(&folder.scenes);
            want.push((
                id.clone(),
                chapter(parts.map(|(id, p)| (id.as_str(), p.typst.as_str()))),
            ));
            if new {
                changed.insert(id.clone());
            }
        }
        for ((place, page), id) in now.pages.iter().zip(&pages) {
            let moved = self.place(id, Kind::Page, place, false)?;
            if self.describe(id, &page.details)? || moved {
                changed.insert(id.clone());
            }
            want.push((id.clone(), format!("\n\n{}", page.typst)));
        }
        let here: HashSet<&String> = chapters.iter().chain(&pages).collect();
        let gone: Vec<(&String, &Text)> = was
            .texts
            .iter()
            .filter(|(id, t)| !t.gone && !here.contains(id))
            .collect();
        for (id, t) in gone {
            self.place(id, t.kind, &t.place, true)?;
            changed.insert(id.clone());
            // Its words may stand in another text now.
            want.push((id.clone(), String::new()));
        }
        // A scene in another chapter than before, whatever became of its words.
        let mut moves = HashSet::new();
        for (scenes, id) in scenes.iter().zip(&chapters) {
            for scene in scenes {
                let home = known.scenes.iter().find(|s| s.0 == *scene);
                if let Some(from) = home.map(|s| &s.3).filter(|from| *from != id) {
                    moves.insert((from.clone(), id.clone()));
                }
            }
        }
        changed.extend(self.write_texts(&want, moves)?);
        if files {
            for name in was.files.keys().chain(now.files.keys()) {
                self.file(name, now.files.get(name).map(String::as_str))?;
            }
        }
        self.doc.commit();
        let mut texts: Vec<String> = changed.into_iter().collect();
        texts.sort();
        Ok(Taken { texts })
    }
}

#[cfg(test)]
#[path = "working_tests.rs"]
pub(crate) mod tests;
