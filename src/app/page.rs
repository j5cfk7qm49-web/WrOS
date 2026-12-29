//! The page being written: whether formatting shows or its signs do, and what
//! the paragraph at the cursor is.

use super::*;
use grimoire_core::clean::{Block, Side};
use grimoire_core::sources;
use std::sync::Arc;
use std::time::SystemTime;

/// How often the sources are looked at for a changed name.
const LOOK: Duration = Duration::from_secs(1);

/// What a paragraph, or the selected ones, can be made into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Heading(u8),
    Plain,
    Quote,
    Bullets,
    Numbers,
    Centre,
    Right,
    /// A new line in the same paragraph.
    NewLine,
}

impl Format {
    pub const ALL: [Format; 10] = [
        Format::Heading(1),
        Format::Heading(2),
        Format::Heading(3),
        Format::Plain,
        Format::Quote,
        Format::Bullets,
        Format::Numbers,
        Format::Centre,
        Format::Right,
        Format::NewLine,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Format::Heading(1) => "Large heading",
            Format::Heading(2) => "Heading",
            Format::Heading(_) => "Small heading",
            Format::Plain => "Ordinary text",
            Format::Quote => "Quotation or poem",
            Format::Bullets => "List",
            Format::Numbers => "Numbered list",
            Format::Centre => "In the middle",
            Format::Right => "On the right",
            Format::NewLine => "New line in the paragraph",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Format::Heading(1) => "Ctrl-Alt-1",
            Format::Heading(2) => "Ctrl-Alt-2",
            Format::Heading(_) => "Ctrl-Alt-3",
            Format::Plain => "Ctrl-Alt-0",
            Format::NewLine => "Shift-Enter",
            _ => "",
        }
    }
}

/// What the project's sources are called where they're cited.
#[derive(Default)]
pub(super) struct CiteNames {
    names: Arc<HashMap<String, String>>,
    looked: Option<Instant>,
    file: Option<(SystemTime, u64)>,
}

fn cite_name(record: &sources::Record) -> Option<String> {
    let last = |name: &serde_json::Value| {
        ["family", "literal"]
            .iter()
            .find_map(|k| name[*k].as_str().map(str::to_string))
    };
    let authors = record.get("author").and_then(|a| a.as_array());
    let name = match authors.map(Vec::as_slice).unwrap_or_default() {
        [] => record.get("title")?.as_str()?.to_string(),
        [one] => last(one)?,
        [one, two] => format!("{} and {}", last(one)?, last(two)?),
        [one, ..] => format!("{} et al.", last(one)?),
    };
    Some(name).filter(|n| !n.trim().is_empty())
}

impl App {
    /// An editor for a scene, showing it the way the writer asked for.
    pub(crate) fn page_editor(&self, text: &str) -> Editor {
        let mut editor = productivity::source_editor(text);
        editor.clean = self.formatting;
        editor.big = self.big_headings();
        editor.names = Arc::clone(&self.cite_names.names);
        editor
    }

    /// Read what the sources are called when their file has changed.
    pub(crate) fn look_up_cite_names(&mut self) {
        let now = Instant::now();
        if self
            .cite_names
            .looked
            .is_some_and(|at| now.duration_since(at) < LOOK)
        {
            return;
        }
        self.cite_names.looked = Some(now);
        let path = self.project.root.join(sources::FILENAME);
        let file = fs::metadata(path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if file == self.cite_names.file {
            return;
        }
        // A temporary read error can clear without a change to the stamp.
        let Ok(snapshot) = sources::Snapshot::open(&self.project.root) else {
            return;
        };
        let names = snapshot
            .sources
            .iter()
            .filter_map(|(key, record)| Some((key.to_string(), cite_name(record)?)))
            .collect();
        self.cite_names.file = file;
        self.cite_names.names = Arc::new(names);
        self.dress_editors();
    }

    /// Pictures of letters need the desk.
    fn big_headings(&self) -> bool {
        let wanted = self.headings != grimoire_core::settings::Headings::Bold;
        cfg!(target_os = "linux") && wanted && !self.linux_console
    }

    /// Both editors, after something about how the page shows them changed.
    pub(crate) fn dress_editors(&mut self) {
        let (clean, names) = (self.formatting, Arc::clone(&self.cite_names.names));
        let big = self.big_headings();
        for editor in std::iter::once(&mut self.editor)
            .chain(self.views.other.as_mut().map(|other| &mut other.editor))
        {
            editor.clean = clean;
            editor.big = big;
            editor.names = Arc::clone(&names);
        }
        self.last_caret = None;
    }

    pub fn toggle_formatting(&mut self) {
        self.formatting = !self.formatting;
        let on = self.formatting;
        Self::save_setting(|s| s.formatting = on);
        self.dress_editors();
        self.msg = if on {
            "formatting shows while you type".into()
        } else {
            "the page shows the signs for formatting".into()
        };
    }

    /// Make the paragraph at the cursor, or the selected ones, something else.
    pub fn format(&mut self, to: Format) {
        if !self.focus.is_editor() || self.open.is_none() {
            self.msg = "open a scene and put the cursor in a paragraph first".into();
            return;
        }
        if self.page_keeps(None) {
            return;
        }
        let (side, block) = match to {
            Format::NewLine => {
                self.editor.delete_selection();
                self.editor.line_break();
                self.flush();
                return;
            }
            Format::Plain => {
                // Asking twice must not bring back what it was.
                if self.editor.paragraph() == (Side::Left, Block::Text)
                    && !self.editor.has_selection()
                {
                    self.msg = "this is ordinary text".into();
                    return;
                }
                (Some(Side::Left), Some(Block::Text))
            }
            Format::Heading(n) => (None, Some(Block::Heading(n))),
            Format::Quote => (None, Some(Block::Quote)),
            Format::Bullets => (None, Some(Block::Bullet)),
            Format::Numbers => (None, Some(Block::Number(1))),
            Format::Centre => (Some(Side::Centre), None),
            Format::Right => (Some(Side::Right), None),
        };
        if self.editor.set_paragraph(side, block) {
            self.flush();
        } else {
            self.msg = "this part is source · it stays as it's written".into();
        }
    }
}

/// The page needs the desk, which only Linux has.
#[cfg(not(target_os = "linux"))]
impl App {
    pub(crate) fn toggle_page(&mut self) {
        self.msg = "the page needs WrOS's desk".into();
    }
    pub(crate) fn toggle_page_beside(&mut self) {
        self.toggle_page();
    }
    pub(crate) fn page_keeps(&mut self, _: Option<Key>) -> bool {
        false
    }
    pub(crate) fn page_move(&mut self, _: Key) -> bool {
        false
    }
    pub(crate) fn page_pointer(&mut self, _: u16, _: u16, _: bool) -> bool {
        false
    }
    pub(crate) fn page_wheel(&mut self, _: u16, _: u16, _: bool) -> bool {
        false
    }
    pub(crate) fn page_busy(&self) -> bool {
        false
    }
    pub(crate) fn page_beside(&self) -> bool {
        false
    }
    pub(crate) fn next_headings(&mut self) {
        self.msg = "big headings need WrOS's desk".into();
    }
    pub(crate) fn heading_pointer(&mut self, _: u16, _: u16, _: bool) -> bool {
        false
    }
}

#[cfg(test)]
impl App {
    pub(crate) fn check_sources_again(&mut self) {
        self.cite_names.looked = None;
        self.look_up_cite_names();
    }
}
