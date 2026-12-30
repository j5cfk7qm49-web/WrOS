//! The page alone, played by a writer who does everything in random order.
//! It's the quick half of `src/ui_tests/player.rs`, which plays the whole desk.

mod writer;

use grimoire_core::editor::Editor;
use writer::hunt::{Dice, Round, hunt};
use writer::page::{Act, Hands, Page, Press, Scene, Words, any};

/// A page with nothing around it.
struct Alone {
    editor: Editor,
    clip: String,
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
                self.clip = e.selected_text().unwrap_or_default();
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

fn play(acts: &[(Act, u64)], round: &mut Round) {
    let mut alone = Alone {
        editor: Editor::from_scene(""),
        clip: String::new(),
    };
    alone.editor.clean = true;
    let mut scene = Scene::new("");
    let mut clip = Vec::new();
    let mut words = Words::default();
    for &(act, seed) in acts {
        let mut page = Page {
            hands: &mut alone,
            scene: &mut scene,
            clip: &mut clip,
            words: &mut words,
            round: &mut *round,
        };
        if let Err(fault) = page.act(act, &mut Dice(seed)) {
            round.fault = Some(fault);
            return;
        }
    }
}

#[test]
fn a_page_keeps_every_word_whatever_a_writer_does() {
    hunt(
        "the page alone",
        300,
        4,
        |seed| {
            let mut dice = Dice(seed.wrapping_mul(7919) + 1);
            (0..40).map(|_| (any(&mut dice), dice.next())).collect()
        },
        |_, acts, round| play(acts, round),
    );
}
