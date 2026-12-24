//! The **Edit query…** box in the Outline (Brain session 11).
//!
//! Type a query and press `Enter` to run it. It runs in the background, so
//! the Outline stays responsive; `Esc` stops it. A stopped query keeps its
//! words. Results are notes: `Enter` opens one and `i` shows where it sits.

use grimoire_brain::bounded_store::{PagedBrain, QueryRun, QueryState};
use grimoire_brain::model::NodeId;
use grimoire_core::editor::Editor;
use ratatui::crossterm::event::KeyCode;

pub(super) struct QueryEditor {
    pub(super) editor: Editor,
    /// Typing goes to the box; otherwise the keys choose a result.
    pub(super) editing: bool,
    run: QueryRun,
    selected: usize,
}

/// What a key in the query box does next.
pub(super) enum Step {
    Stay(Option<String>),
    Close,
    Open(NodeId, String),
    Placements(NodeId),
}

impl QueryEditor {
    pub(super) fn new(text: String) -> Self {
        let mut editor = Editor::from_text(&text);
        editor.scene_end();
        Self {
            editor,
            editing: true,
            run: QueryRun::new(text),
            selected: 0,
        }
    }

    pub(super) fn text(&self) -> String {
        self.editor.text()
    }

    fn results(&self) -> &[grimoire_brain::bounded_store::QueryRow] {
        match &self.run.state {
            QueryState::Done { rows, .. } => rows,
            _ => &[],
        }
    }

    /// The chosen result, when the keys are choosing one.
    pub(super) fn selection(&self) -> Option<usize> {
        (!self.editing).then_some(self.selected)
    }

    pub(super) fn rows(&self) -> usize {
        self.results().len()
    }

    pub(super) fn selected_item(&self) -> Option<NodeId> {
        if self.editing {
            return None;
        }
        self.results()
            .get(self.selected)
            .and_then(|row| row.items.first())
            .map(|(item, _)| *item)
    }

    pub(super) fn lines(&self) -> Vec<String> {
        match &self.run.state {
            QueryState::Idle => {
                vec!["For example: return (?i) where type(?i, @Interview), incomplete(?i).".into()]
            }
            QueryState::Running => vec!["Running… Esc stops it.".into()],
            QueryState::Stopped(message) => vec![message.clone()],
            QueryState::Done { rows, .. } if rows.is_empty() => vec!["No matching notes.".into()],
            QueryState::Done { rows, truncated } => {
                let mut lines: Vec<String> = rows
                    .iter()
                    .map(|row| {
                        row.items
                            .iter()
                            .map(|(_, title)| title.as_str())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                    .collect();
                if *truncated {
                    lines.push("More notes match. Narrow the query to see them all.".into());
                }
                lines
            }
        }
    }

    pub(super) fn hint(&self) -> &'static str {
        if self.run.is_running() {
            " Esc Stop the query"
        } else if self.editing {
            " Enter Run   ↓ Results   Esc Close (the query is kept)"
        } else {
            " Enter Open   I Show placements   ↑ Edit the query   Esc Close"
        }
    }

    /// Pick up a finished run. Returns a line for the status bar.
    pub(super) fn poll(&mut self) -> Option<String> {
        if !self.run.poll() {
            return None;
        }
        Some(self.finished())
    }

    fn finished(&mut self) -> String {
        match &self.run.state {
            QueryState::Done { rows, .. } => {
                self.selected = 0;
                if rows.is_empty() {
                    "No matching notes.".into()
                } else {
                    self.editing = false;
                    format!("{} matching notes.", rows.len())
                }
            }
            QueryState::Stopped(message) => message.clone(),
            _ => String::new(),
        }
    }

    pub(super) fn is_running(&self) -> bool {
        self.run.is_running()
    }

    #[cfg(test)]
    pub(super) fn set_running_for_test(&mut self) {
        self.run.state = QueryState::Running;
    }

    /// Wait for the run. Tests only.
    #[cfg(test)]
    pub(super) fn wait(&mut self) -> Option<String> {
        self.run.wait(std::time::Duration::from_secs(10));
        Some(self.finished())
    }

    pub(super) fn key(&mut self, store: &mut PagedBrain, code: KeyCode) -> anyhow::Result<Step> {
        if self.run.is_running() {
            if code == KeyCode::Esc {
                self.run.cancel();
                self.editing = true;
                return Ok(Step::Stay(Some(
                    "Query stopped. Your query is still here to edit.".into(),
                )));
            }
            return Ok(Step::Stay(Some(
                "The query is running. Esc stops it.".into(),
            )));
        }
        if self.editing {
            match code {
                KeyCode::Esc => return Ok(Step::Close),
                KeyCode::Enter => {
                    self.run.text = self.editor.text();
                    self.run.start(store).map_err(anyhow::Error::msg)?;
                    if let QueryState::Stopped(message) = &self.run.state {
                        return Ok(Step::Stay(Some(message.clone())));
                    }
                    return Ok(Step::Stay(None));
                }
                KeyCode::Down if self.rows() > 0 => self.editing = false,
                KeyCode::Left => self.editor.left(),
                KeyCode::Right => self.editor.right(),
                KeyCode::Home => self.editor.scene_start(),
                KeyCode::End => self.editor.scene_end(),
                KeyCode::Backspace => self.editor.backspace(),
                KeyCode::Delete => self.editor.delete(),
                KeyCode::Char(c) if !c.is_control() => self.editor.insert(c),
                _ => {}
            }
            return Ok(Step::Stay(None));
        }
        match code {
            KeyCode::Esc => return Ok(Step::Close),
            KeyCode::Up if self.selected == 0 => self.editing = true,
            KeyCode::Up => self.selected -= 1,
            KeyCode::Down => self.selected = (self.selected + 1).min(self.rows().saturating_sub(1)),
            KeyCode::Enter => {
                if let Some((item, title)) = self
                    .results()
                    .get(self.selected)
                    .and_then(|row| row.items.first())
                {
                    return Ok(Step::Open(*item, title.clone()));
                }
            }
            KeyCode::Char('i' | 'I') => {
                if let Some(item) = self.selected_item() {
                    return Ok(Step::Placements(item));
                }
            }
            _ => {}
        }
        Ok(Step::Stay(None))
    }
}
