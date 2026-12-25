//! The box that puts a picture in a scene. The file is copied into the project
//! when it isn't there yet, and the line that names it is a paragraph of its own.

use super::*;
use crate::books::typed_path;
use grimoire_core::pictures;

const FILE: usize = 0;
const WORDS: usize = 1;
const ROWS: usize = 2;
const LONG: usize = 1000;

impl App {
    pub(crate) fn ask_for_picture(&mut self) {
        let Some(i) = self.open.filter(|_| self.focus.is_editor()) else {
            self.msg = "open a scene and put the cursor where the picture goes first".into();
            return;
        };
        if self.project.nodes[i].read_only || self.project.nodes[i].never_read() {
            self.msg = "this scene can only be read, so no picture can go in".into();
            return;
        }
        self.caret = None;
        self.overlay = Overlay::InsertPicture {
            sel: FILE,
            fields: vec![String::new(); ROWS],
        };
    }

    pub(super) fn on_insert_picture_key(&mut self, key: Key) {
        let Overlay::InsertPicture { sel, fields } = &mut self.overlay else {
            return;
        };
        if kit::next_row(key, sel, ROWS, &mut self.caret) {
            return;
        }
        match key {
            Key::Esc => {
                self.caret = None;
                self.overlay = Overlay::None;
            }
            Key::Enter if *sel == FILE => {
                *sel = WORDS;
                self.caret = None;
            }
            Key::Enter => self.insert_picture(),
            _ => {
                let words = *sel == WORDS;
                line::edit(&mut fields[*sel], &mut self.caret, key, LONG, |c| {
                    !words || !pictures::NOT_IN_WORDS.contains(&c)
                });
            }
        }
    }

    fn insert_picture(&mut self) {
        let Overlay::InsertPicture { sel, fields } = &mut self.overlay else {
            return;
        };
        let Some(from) = typed_path(&self.project.root, &fields[FILE]) else {
            *sel = FILE;
            self.caret = None;
            self.msg = "type where the picture is first".into();
            return;
        };
        let words = fields[WORDS].clone();
        let Some(i) = self.open else {
            return;
        };
        let ready = self
            .ensure_document_claims()
            .and_then(|()| self.check_document(self.views.active).map(|_| ()))
            .and_then(|()| pictures::bring(&self.project.root, &from));
        let file = match ready {
            Ok(file) => file,
            Err(e) => {
                self.msg = format!("no picture put in: {e:#}");
                return;
            }
        };
        let line = pictures::line(&words, &file);
        if !self.editor.insert_paragraph(&line) {
            self.msg =
                "that's inside a note to yourself. Put the cursor outside it for a picture".into();
            return;
        }
        self.caret = None;
        self.overlay = Overlay::None;
        self.project.nodes[i].body = self.editor.text();
        self.mark_changed(i);
        self.last_caret = None;
        self.manual_scroll = false;
        self.replace_undoable = false;
        self.replace_redoable = false;
        self.msg = "the picture is in the scene. Undo takes it out again".into();
    }
}

/// What there is to say about the file that is typed.
fn file_says(root: &Path, typed: &str) -> String {
    let Some(from) = typed_path(root, typed) else {
        return "Type where a JPEG or a PNG is, or drop the picture on this window.".into();
    };
    if !from.is_file() {
        "There's no picture there.".into()
    } else if grimoire_core::export::is_cover(&from) {
        "There it is. The project keeps a copy, in its pictures folder.".into()
    } else {
        "That isn't a JPEG or a PNG, the two kinds every export can print.".into()
    }
}

pub(super) fn draw(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::InsertPicture { sel, fields } = &app.overlay else {
        return;
    };
    let about = file_says(&app.project.root, &fields[FILE]);
    kit::Form {
        title: "INSERT PICTURE",
        says: "It goes after the paragraph the cursor is in, and prints in every export.",
        rows: vec![
            kit::Row {
                label: "File",
                value: kit::Value::words(&fields[FILE], "~/Pictures/harbour.jpg"),
                about: &about,
            },
            kit::Row {
                label: "Words under it",
                value: kit::Value::words(&fields[WORDS], "none"),
                about: "They print under the picture, and tell a listener what it shows.",
            },
        ],
        sel: *sel,
        enter: if *sel == FILE { "next" } else { "put it in" },
        esc: "cancel",
        width: 72,
    }
    .draw(f, app, area, t);
}
