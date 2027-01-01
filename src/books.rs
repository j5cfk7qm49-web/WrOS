//! Which books this machine has had open: the last one, which `grimoire`
//! with no arguments opens, and a few before it for *Open another book…*.
//! `~/.config/grimoire/state.toml`, one `key = "value"` per line.

use grimoire_core::paths::home;
use std::path::{Path, PathBuf};

/// How many books *Open another book…* remembers.
const KEEP: usize = 8;

/// Where the shelf looks for books on this laptop.
pub fn documents() -> PathBuf {
    grimoire_core::shelf::home()
}

/// Where a first-time book goes if the writer never names one.
pub fn default_root() -> PathBuf {
    documents().join("Grimoire")
}

pub fn state_path() -> PathBuf {
    home().join(".config").join("grimoire").join("state.toml")
}

pub fn is_book(p: &Path) -> bool {
    grimoire_core::projects_shelf::is_book(p)
}

/// Shorten the home folder to ~ so printed paths stay readable.
pub fn pretty(p: &Path) -> String {
    let s = p.display().to_string();
    // Windows canonicalises to the \\?\C:\… form; nobody wants to read that.
    let s = s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s);
    let h = home().display().to_string();
    match s.strip_prefix(&h) {
        Some(rest) if h != "." => format!("~{rest}"),
        _ => s,
    }
}

fn values(state: &Path, key: &str) -> Vec<PathBuf> {
    let Ok(s) = std::fs::read_to_string(state) else {
        return Vec::new();
    };
    let lead = format!("{key} = ");
    s.lines()
        .filter_map(|l| l.strip_prefix(&lead))
        .map(|v| v.trim().trim_matches('"'))
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .collect()
}

pub fn last(state: &Path) -> Option<PathBuf> {
    let last = values(state, "last").into_iter().next()?;
    if let Some(parent) = last.parent()
        && last
            .symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        grimoire_core::book_copy::recover_replacements(parent);
    }
    #[cfg(unix)]
    if last
        .symlink_metadata()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        && let Some(moved) = read_move(state)
        && moved.last == last
        && project_folder(&moved.to).ok() == Some(moved.folder)
        && is_book(&moved.to)
    {
        return Some(moved.to);
    }
    Some(last)
}

#[cfg(unix)]
#[derive(serde::Deserialize, serde::Serialize)]
struct ProjectMove {
    last: PathBuf,
    to: PathBuf,
    folder: (u64, u64),
}

#[cfg(unix)]
fn project_folder(path: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let folder = path.symlink_metadata()?;
    if !folder.is_dir() {
        return Err(std::io::Error::other("The project needs a folder."));
    }
    Ok((folder.dev(), folder.ino()))
}

#[cfg(unix)]
fn move_record(state: &Path) -> PathBuf {
    state.with_extension("move.json")
}

#[cfg(unix)]
fn read_move(state: &Path) -> Option<ProjectMove> {
    use std::io::Read;
    const LIMIT: u64 = 32 * 1024;
    let file = grimoire_core::book_copy::open_regular(&move_record(state)).ok()?;
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > LIMIT {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

pub fn prepare_move(state: &Path, from: &Path, to: &Path) -> anyhow::Result<()> {
    #[cfg(unix)]
    {
        let last = values(state, "last").into_iter().next();
        if let Some(last) = last.filter(|path| path.canonicalize().ok().as_deref() == Some(from)) {
            let moving = ProjectMove {
                last,
                to: to.to_owned(),
                folder: project_folder(from)?,
            };
            grimoire_core::atomic::write_private(
                &move_record(state),
                &serde_json::to_vec(&moving)?,
            )?;
        }
    }
    #[cfg(not(unix))]
    let _ = (state, from, to);
    Ok(())
}

/// The books opened here, newest first, leaving out any that have gone.
pub fn recent(state: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in values(state, "last")
        .into_iter()
        .chain(values(state, "recent"))
    {
        if is_book(&p) && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// `root` is the book open now: next launch opens it, and it heads the list.
pub fn remember(state: &Path, root: &Path) {
    if let Some(dir) = state.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut body = format!("last = \"{}\"\n", root.display());
    for p in recent(state)
        .into_iter()
        .filter(|p| p != root)
        .take(KEEP - 1)
    {
        body.push_str(&format!("recent = \"{}\"\n", p.display()));
    }
    let _ = grimoire_core::atomic::write_text(state, &body);
}

/// Drop `root` from the books remembered here, after it was deleted.
pub fn forget(state: &Path, root: &Path) {
    let keep: Vec<PathBuf> = recent(state).into_iter().filter(|p| p != root).collect();
    let mut body = String::new();
    for (i, p) in keep.iter().enumerate() {
        let key = if i == 0 { "last" } else { "recent" };
        body.push_str(&format!("{key} = \"{}\"\n", p.display()));
    }
    let _ = grimoire_core::atomic::write_text(state, &body);
}

/// A book's title from its `novel.toml`, or its folder's name.
pub fn title(root: &Path) -> String {
    std::fs::read_to_string(grimoire_core::project_files::path(
        root,
        grimoire_core::project_files::FileKind::Settings,
    ))
    .ok()
    .and_then(|s| {
        s.lines()
            .find_map(|l| l.strip_prefix("title = "))
            .map(|v| v.trim().trim_matches('"').to_string())
    })
    .filter(|t| !t.is_empty())
    .unwrap_or_else(|| {
        root.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".into())
    })
}

/// A book's folder name, which is how the writer finds it on disk.
pub fn title_of_folder(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| title(root))
}

/// A new folder in `dir` for a book called `title`, numbered if that name
/// is taken.
pub fn beside(dir: &Path, title: &str) -> PathBuf {
    let name = grimoire_core::names::stem(title).replace('-', " ");
    let mut path = dir.join(&name);
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{name} {n}"));
        n += 1;
    }
    path
}

/// "12 chapters, 40 scenes, 84,210 words".
pub fn tally(d: &grimoire_core::import::Draft) -> String {
    let n = |k: usize, one: &str, many: &str| {
        format!(
            "{} {}",
            grimoire_core::manuscript::commas(k),
            if k == 1 { one } else { many }
        )
    };
    format!(
        "{}, {}, {}",
        n(d.chapters(), "chapter", "chapters"),
        n(d.scenes(), "scene", "scenes"),
        n(d.words(), "word", "words")
    )
}

/// What was typed for a book's folder, as a path: `~/…` and `/…` are taken
/// as they are, and a plain name goes in the books folder, `home`, where
/// every book started by name is kept.
pub fn typed_path(books_home: &Path, typed: &str) -> Option<PathBuf> {
    // A file dragged into the terminal arrives quoted, or with its spaces
    // escaped.
    let typed = typed.trim().trim_matches(['\'', '"']);
    let unescaped = if cfg!(windows) {
        typed.to_string()
    } else {
        typed.replace("\\ ", " ")
    };
    let typed = unescaped.as_str();
    if typed.is_empty() {
        return None;
    }
    if typed == "~" {
        return Some(home());
    }
    if let Some(rest) = typed.strip_prefix("~/") {
        return Some(home().join(rest));
    }
    let p = PathBuf::from(typed);
    if p.is_absolute() {
        return Some(p);
    }
    Some(books_home.join(typed))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder can be called that, and WrOS opens it the first time.
    #[test]
    fn a_project_whose_folder_ends_in_a_quote_mark_is_opened_again() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("state.toml");
        let root = dir.path().join("The \"Lamp\"");
        std::fs::create_dir_all(root.join("manuscript")).unwrap();
        remember(&state, &root);
        assert_eq!(last(&state), Some(root));
    }

    /// The list of projects shows it right, by another way of reading it.
    #[test]
    fn a_title_with_quote_marks_is_shown_as_it_was_typed() {
        let dir = tempfile::tempdir().unwrap();
        let typed = "The \"Lamp\"";
        let root = dir.path().join("Lamp");
        let novel = grimoire_core::project::Template::Novel;
        novel.scaffold(&root, Some(typed)).unwrap();
        assert_eq!(grimoire_core::projects_shelf::title_of(&root), typed);
        assert_eq!(title(&root), typed);
    }

    #[test]
    fn the_newest_book_leads_and_gone_ones_drop_out() {
        let dir = std::env::temp_dir().join(format!("grimoire-books-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let book = |n: &str| {
            let p = dir.join(n);
            std::fs::create_dir_all(p.join("manuscript")).unwrap();
            p
        };
        let (a, b, c) = (book("a"), book("b"), book("c"));
        let state = dir.join("state.toml");
        for p in [&a, &b, &c, &a] {
            remember(&state, p);
        }
        assert_eq!(last(&state), Some(a.clone()));
        assert_eq!(recent(&state), vec![a.clone(), c.clone(), b.clone()]);
        std::fs::remove_dir_all(&b).unwrap();
        assert_eq!(recent(&state), vec![a, c]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_plain_name_goes_in_the_books_folder() {
        // Wherever the open book happens to be, a book started by name is
        // kept with the others.
        let open = Path::new("/home/me/Documents/Grimoire Books");
        assert_eq!(
            typed_path(open, "The Long Night"),
            Some(PathBuf::from(
                "/home/me/Documents/Grimoire Books/The Long Night"
            ))
        );
        assert_eq!(
            typed_path(open, "/elsewhere/Book"),
            Some(PathBuf::from("/elsewhere/Book"))
        );
        assert_eq!(typed_path(open, "  "), None);
        assert_eq!(
            typed_path(open, "'/drafts/My Novel.docx'"),
            Some(PathBuf::from("/drafts/My Novel.docx"))
        );
        if !cfg!(windows) {
            assert_eq!(
                typed_path(open, "/drafts/My\\ Novel.docx"),
                Some(PathBuf::from("/drafts/My Novel.docx"))
            );
        }
    }
}
