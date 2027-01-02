//! Moving an old project to the new format, and the plain copies that were
//! changed outside WrOS. Both are opened from "Where this project is kept".

use super::kept::wrap_to;
use super::*;
use grimoire_book::convert::{self, Step, Unsettled};
use grimoire_book::store::Edited;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};

/// How often a move starts again when something wrote in the old project
/// while it was copied.
const TRIES: usize = 3;

/// What the box shows.
#[derive(Debug, Clone, PartialEq)]
pub enum NewFormat {
    /// What it does, and what has to be settled first.
    Ask(Vec<Unsettled>),
    Moving(String),
    Copies {
        all: Vec<Edited>,
        sel: usize,
    },
}

enum Said {
    Step(Step),
    Done(Result<PathBuf, String>),
}

/// A move that's going on, on a thread of its own.
pub(crate) struct Moving {
    stop: Arc<AtomicBool>,
    said: Receiver<Said>,
}

impl Drop for Moving {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn words_for(step: Step) -> String {
    match step {
        Step::Copying { files } => format!("Copying: {} files so far", thousands(files as usize)),
        Step::Building => "Making the book file".into(),
        Step::Checking => "Comparing every word with the old project".into(),
    }
}

impl App {
    pub(crate) fn can_move_format(&self) -> bool {
        convert::can_move(&self.project.root)
    }

    pub(crate) fn changed_copies(&self) -> usize {
        self.book_file.as_ref().map_or(0, |b| b.copies.len())
    }

    /// Say once that this project can move, and every time that it has.
    pub(crate) fn note_format(&mut self) {
        let root = &self.project.root;
        if !convert::is_old(root) {
            return;
        }
        if let Some(new) = convert::moved_to(root) {
            self.deck.shell.notices.push(&format!(
                "This is the old project. It moved to {}, and what you write here won't be there.",
                books::pretty(&new)
            ));
            return;
        }
        let told = root.join(".grimoire").join("new-format-told");
        if !told.exists() && fs::write(&told, "shown\n").is_ok() {
            self.deck.shell.notices.push(
                "WrOS has a new format for this project · Project › This project › Where this project is kept",
            );
        }
    }

    pub(crate) fn note_saved_after_move(&mut self, root: &Path) {
        if self.book_file.is_some() || !convert::is_old(root) {
            return;
        }
        if let Some(new) = convert::moved_to(root) {
            let notice = format!(
                "Your words were saved in the old project. You can copy them into the new project at {}.",
                books::pretty(&new)
            );
            if !self.deck.shell.notices.iter().any(|said| said == notice) {
                self.deck.shell.notices.push(&notice);
            }
        }
    }

    pub(crate) fn open_new_format(&mut self) {
        if !self.save_before_project_change() || self.project.dirty_count() != 0 {
            return;
        }
        match convert::unsettled(&self.project) {
            Ok(left) => self.overlay = Overlay::NewFormat(NewFormat::Ask(left)),
            Err(e) => self.msg = format!("couldn't look through the project: {e:#}"),
        }
    }

    pub(crate) fn open_changed_copies(&mut self) {
        let all = self
            .book_file
            .as_ref()
            .map_or_else(Vec::new, |b| b.copies.clone());
        if !all.is_empty() {
            self.overlay = Overlay::NewFormat(NewFormat::Copies { all, sel: 0 });
        }
    }

    pub(super) fn on_new_format_key(&mut self, key: Key) {
        let Overlay::NewFormat(shown) = &mut self.overlay else {
            return;
        };
        match shown {
            NewFormat::Ask(left) => match key {
                Key::Enter if left.is_empty() => self.start_moving(),
                Key::Enter | Key::Esc => self.overlay = Overlay::None,
                _ => {}
            },
            NewFormat::Moving(_) => {
                if key == Key::Esc
                    && let Some(moving) = &self.moving
                {
                    // The conversion may already have published the new project.
                    moving.stop.store(true, Ordering::Relaxed);
                }
            }
            NewFormat::Copies { all, sel } => {
                if list_nav(key, sel, all.len(), LIST) {
                    return;
                }
                let take = match key {
                    Key::Enter => true,
                    Key::Char('n' | 'N') => false,
                    Key::Esc => {
                        self.overlay = Overlay::None;
                        return;
                    }
                    _ => return,
                };
                let edited = all.remove(*sel);
                *sel = (*sel).min(all.len().saturating_sub(1));
                if all.is_empty() {
                    self.overlay = Overlay::None;
                }
                if !self.save_before_project_change() || self.project.dirty_count() != 0 {
                    self.overlay = Overlay::None;
                    return;
                }
                if let Some(book) = &mut self.book_file {
                    book.settle(edited, take);
                }
            }
        }
    }

    fn start_moving(&mut self) {
        if self.deck.shell.backup.job.is_some() {
            self.msg = "a backup is running · move the project when it finishes".into();
            return;
        }
        if self.deck.shell.backup.sync.has_work() {
            self.msg = "Google Drive is syncing · move the project when it finishes".into();
            return;
        }
        if !self.save_before_leaving() {
            self.overlay = Overlay::None;
            self.msg = format!("{} · so the project stays as it is", self.msg);
            return;
        }
        let (say, said) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, root) = (Arc::clone(&stop), self.project.root.clone());
        let work = move || {
            let mut tries = 0;
            let done = loop {
                tries += 1;
                let done = convert::convert(&root, &stopped, &mut |s| {
                    let _ = say.send(Said::Step(s));
                });
                if done.is_ok()
                    || stopped.load(Ordering::Relaxed)
                    || tries == TRIES
                    || convert::moved_to(&root).is_some()
                {
                    break done;
                }
            };
            let _ = say.send(Said::Done(done.map_err(|e| format!("{e:#}"))));
        };
        if let Err(e) = std::thread::Builder::new()
            .name("new format".into())
            .spawn(work)
        {
            self.msg = format!("couldn't start: {e}");
            return;
        }
        self.moving = Some(Moving { stop, said });
        self.overlay = Overlay::NewFormat(NewFormat::Moving(words_for(Step::Copying { files: 0 })));
    }

    /// How the move is getting on, and what the book file's thread has to say.
    pub(crate) fn tick_book_file(&mut self, now: std::time::Instant) {
        if let Some(book) = &mut self.book_file
            && let Some(what) = book.tick(now)
        {
            self.deck.shell.notices.push(&what);
        }
        let Some(moving) = &self.moving else { return };
        let last = match moving.said.try_recv() {
            Ok(first) => moving.said.try_iter().last().unwrap_or(first),
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Said::Done(Err("the move stopped".into())),
        };
        match last {
            Said::Step(step) => {
                if let Overlay::NewFormat(NewFormat::Moving(words)) = self.box_behind_help() {
                    *words = words_for(step);
                }
            }
            Said::Done(done) => {
                self.moving = None;
                let shown = self.box_behind_help();
                if matches!(shown, Overlay::NewFormat(NewFormat::Moving(_))) {
                    *shown = Overlay::None;
                }
                self.moved(done);
            }
        }
    }

    fn moved(&mut self, done: Result<PathBuf, String>) {
        let new = match done {
            Ok(new) => new,
            Err(e) => {
                self.msg = e;
                return;
            }
        };
        let old = self.project.root.clone();
        let synced = old.join(".grimoire/sync.json").is_file();
        if self.open_book(&new) {
            self.msg = format!(
                "moved to {} · the old project is still in {}{}",
                books::pretty(&new),
                books::pretty(&old),
                if synced {
                    " · it no longer syncs, so turn on Google Drive sync here"
                } else {
                    ""
                }
            );
        } else {
            self.msg = format!(
                "moved to {}, but it couldn't open: {}",
                books::pretty(&new),
                self.msg
            );
        }
    }
}

pub(super) fn draw_new_format(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::NewFormat(shown) = &app.overlay else {
        return;
    };
    let width = 70.min(area.width.saturating_sub(2)).max(30);
    let iw = width as usize - 4;
    let dim = Style::default().fg(t.dim);
    let text = Style::default().fg(t.text);
    let mut lines: Vec<Line> = Vec::new();
    let mut say = |words: &str, style: Style| {
        for l in wrap_to(words, iw) {
            lines.push(Line::from(Span::styled(format!(" {l}"), style)));
        }
    };
    let mut keys: Vec<(&str, &str)> = Vec::new();
    let title = match shown {
        NewFormat::Ask(left) => {
            if left.is_empty() {
                say(
                    "WrOS makes a new project beside this one, with every word and its history. It keeps one book file that knows each paragraph, and plain Typst copies you can read anywhere.",
                    text,
                );
                say("", text);
                say(
                    "This project stays where it is. It stops syncing with Google Drive, and what you write in it later won't reach the new one. A project moves once, so do it on one laptop.",
                    text,
                );
                say("", text);
                say("RC36 and earlier can't use the new one's book file.", dim);
                keys.push(("↵", "make the new project"));
                keys.push(("esc", "not now"));
            } else {
                say(
                    "A few things need you first, so that no words get mixed up:",
                    text,
                );
                say("", text);
                for one in left.iter().take(8) {
                    say(&format!("· {} {}", one.what, one.why), text);
                }
                if left.len() > 8 {
                    say(&format!("and {} more", left.len() - 8), dim);
                }
                keys.push(("esc", "close"));
            }
            "MOVE TO THE NEW FORMAT"
        }
        NewFormat::Moving(step) => {
            say(step, text);
            say("", text);
            say("Press Esc to ask WrOS to stop.", dim);
            say(
                "If the move has already finished, the new project opens.",
                dim,
            );
            keys.push(("esc", "ask to stop"));
            "MOVING TO THE NEW FORMAT"
        }
        NewFormat::Copies { all, sel } => {
            say(
                "These plain copies were changed outside WrOS. Take a change in, or leave it out and keep it as a file beside the copy.",
                text,
            );
            say("", text);
            let from = sel.saturating_sub(7);
            for (i, one) in all.iter().enumerate().skip(from).take(8) {
                let on = i == *sel;
                let style = if on {
                    Style::default().fg(t.accent).add_modifier(Modifier::BOLD)
                } else {
                    text
                };
                let mark = if on { "▸" } else { " " };
                let name = one.file.strip_prefix("typst/").unwrap_or(&one.file);
                say(
                    &format!("{mark} {}", truncate(name, iw.saturating_sub(2))),
                    style,
                );
            }
            keys.push(("↵", "take it in"));
            keys.push(("n", "leave it out"));
            keys.push(("esc", "later"));
            "CHANGED COPIES"
        }
    };
    kit::leave_out(&mut lines, area.height.saturating_sub(4) as usize, t);
    lines.push(Line::from(""));
    let mut row = vec![Span::raw(" ")];
    for (key, what) in keys {
        row.push(Span::styled(key, key_style(t)));
        row.push(Span::styled(format!(" {what}   "), dim));
    }
    lines.push(Line::from(row));
    let box_area = centred(area, width, lines.len() as u16 + 2);
    f.render_widget(Clear, box_area);
    let block = pane_block(title, true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    f.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
impl App {
    pub(crate) fn completed_move_for_test(&mut self, to: PathBuf) {
        let (tx, said) = mpsc::channel();
        tx.send(Said::Done(Ok(to))).unwrap();
        self.moving = Some(Moving {
            stop: Arc::default(),
            said,
        });
        self.overlay = Overlay::NewFormat(NewFormat::Moving(String::new()));
    }
}
