//! A page with nothing around it, for the tests that need no desk.

use crate::writer::page::{Hands, Press};
use grimoire_core::editor::Editor;

/// A page with nothing around it.
pub struct Alone {
    pub editor: Editor,
    pub clip: String,
}

impl Hands for Alone {
    fn editor(&self) -> &Editor {
        &self.editor
    }
    fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }
    fn press(&mut self, key: Press) {
        let e = &mut self.editor;
        match key {
            Press::Char(c) => {
                e.delete_selection();
                e.insert(c);
            }
            Press::Enter => {
                e.delete_selection();
                e.newline();
            }
            Press::ShiftEnter => {
                e.delete_selection();
                e.line_break();
            }
            Press::Backspace => {
                if !e.delete_selection() {
                    e.backspace();
                }
            }
            Press::Delete => {
                if !e.delete_selection() {
                    e.delete();
                }
            }
            Press::WordBack => e.delete_word_back(),
            Press::WordOn => e.delete_word_forward(),
            Press::Copy => self.clip = e.selected_text().unwrap_or_default(),
            Press::Cut => {
                self.clip = e.selected_text_for_cut().unwrap_or_default();
                e.delete_selection();
            }
            Press::Paste => e.replace_selection_with(&self.clip),
            Press::Undo => drop(e.undo()),
            Press::Redo => drop(e.redo()),
            Press::Italic => drop(e.toggle_wrap("*")),
            Press::Bold => drop(e.toggle_wrap("**")),
            Press::SelectAll => e.select_all(),
            Press::Right => {
                e.clear_selection();
                e.right();
            }
            Press::ShiftRight => {
                e.extend_from_here();
                e.right();
            }
            Press::Top => {
                e.clear_selection();
                e.scene_start();
            }
            Press::ParagraphDown => {
                e.clear_selection();
                e.paragraph_down();
            }
            Press::ShiftParagraphDown => {
                e.extend_from_here();
                e.paragraph_down();
            }
            Press::Format(side, block) => drop(e.set_paragraph(side, block)),
        }
    }
    fn paste_outside(&mut self, text: &str) {
        self.editor.replace_selection_with(text);
    }
    fn clip(&self) -> String {
        self.clip.clone()
    }
}

impl Alone {
    pub fn new(raw: &str) -> Alone {
        let mut editor = Editor::from_scene(raw);
        editor.clean = true;
        Alone {
            editor,
            clip: String::new(),
        }
    }
}
