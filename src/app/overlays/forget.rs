//! Forget history: what goes, what stays, and the project's name typed as the
//! yes. `crates/grimoire-book/src/forget.rs` does the work here on the laptop,
//! and `wros-sync` clears Google Drive when it can be reached.

use super::kept::wrap_to;
use super::*;
use crate::backup_service::{Job, spawn_work};
use grimoire_book::convert::Unsettled;
use grimoire_book::forget::{self, Past};
use grimoire_book::store::is_there;

/// How often clearing Google Drive is tried again.
const AGAIN: Duration = Duration::from_secs(10 * 60);

/// What the box shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Forget {
    /// What has to be settled first.
    First(Vec<Unsettled>),
    Ask {
        past: Past,
        /// The Trash, milestones and variants stay.
        keep_drafts: bool,
        typed: String,
        /// The first row shown, where the screen is too small for all.
        top: std::cell::Cell<usize>,
    },
    Working,
}

/// Clearing what Google Drive still has of this project's past.
#[derive(Default)]
pub(crate) struct OnDrive {
    job: Option<Job<serde_json::Value>>,
    /// How often the past had been forgotten when it began.
    times: u64,
    next: Option<Instant>,
}

#[cfg(test)]
impl OnDrive {
    pub(crate) fn is_running(&self) -> bool {
        self.job.is_some()
    }
}

impl App {
    pub(crate) fn open_forget(&mut self) {
        if !self.save_before_project_change() || self.project.dirty_count() != 0 {
            return;
        }
        let root = &self.project.root;
        if !is_there(root) {
            self.msg = "forgetting history needs the new format · Project › This project › Where this project is kept".into();
            return;
        }
        if sessions::history_in_book(root) {
            self.msg = "this project has a Git history of its own, in its .git folder · WrOS leaves that alone, so it can't forget".into();
            return;
        }
        let first = self.before_forgetting();
        self.overlay = Overlay::Forget(if first.is_empty() {
            Forget::Ask {
                past: forget::past(root),
                keep_drafts: false,
                typed: String::new(),
                top: Default::default(),
            }
        } else {
            Forget::First(first)
        });
    }

    /// Words that wait for a decision would go without one.
    fn before_forgetting(&self) -> Vec<Unsettled> {
        let root = &self.project.root;
        let mut out = Vec::new();
        let mut say = |what: String, why: &str| {
            out.push(Unsettled {
                what,
                why: why.into(),
            });
        };
        for one in recovery::pending(&self.project) {
            let at = one.scene.strip_prefix(root).unwrap_or(&one.scene);
            say(
                at.display().to_string(),
                "has recovered words to decide about",
            );
        }
        for one in &self.deck.shell.backup.sync.pending {
            say(one.path.clone(), "was changed here and on Google Drive");
        }
        for one in self.book_file.iter().flat_map(|b| &b.copies) {
            say(one.file.clone(), "was changed outside WrOS");
        }
        out
    }

    pub(super) fn on_forget_key(&mut self, key: Key) {
        // As for deleting: a folder always has a name, and a title can be empty.
        let name = crate::books::title_of_folder(&self.project.root);
        let Overlay::Forget(shown) = &mut self.overlay else {
            return;
        };
        match shown {
            Forget::First(_) => {
                if matches!(key, Key::Enter | Key::Esc) {
                    self.overlay = Overlay::None;
                }
            }
            Forget::Ask {
                keep_drafts,
                typed,
                top,
                ..
            } => match key {
                Key::Up => top.set(top.get().saturating_sub(1)),
                Key::Down => top.set(top.get().saturating_add(1)),
                Key::Esc => self.overlay = Overlay::None,
                Key::Tab | Key::BackTab => *keep_drafts = !*keep_drafts,
                Key::Backspace => {
                    typed.pop();
                }
                Key::Char(c) if typed.chars().count() < name.chars().count().max(200) => {
                    typed.push(c);
                }
                Key::Enter if typed.trim() != name.trim() => {
                    self.msg = format!("type {name} exactly to forget its history");
                }
                Key::Enter => {
                    let keep_drafts = *keep_drafts;
                    self.start_forgetting(keep_drafts);
                }
                _ => {}
            },
            // It can't be stopped halfway, and it doesn't take long.
            Forget::Working => {}
        }
    }

    fn start_forgetting(&mut self, keep_drafts: bool) {
        let backup = &self.deck.shell.backup;
        let busy = if backup.job.is_some() {
            Some("a backup is running")
        } else if backup.sync.has_work() {
            Some("Google Drive is syncing")
        } else {
            None
        };
        if let Some(busy) = busy {
            self.msg = format!("{busy} · forget the history when it finishes");
            return;
        }
        // Something may have come in while the box was open.
        let first = self.before_forgetting();
        if !first.is_empty() {
            self.overlay = Overlay::Forget(Forget::First(first));
            return;
        }
        if !self.save_before_leaving() {
            self.overlay = Overlay::None;
            self.msg = format!("{} · so its history stays", self.msg);
            return;
        }
        // Neither thread may write in the past while it goes.
        if let Some(timeline) = self.timeline.take() {
            timeline.finish();
        }
        let root = self.project.root.clone();
        if let Some(book) = self.book_file.take()
            && !book.finish(crate::book_file::WAIT)
        {
            self.overlay = Overlay::None;
            self.reopen_after_forgetting();
            self.msg = "the project's folder doesn't answer · so its history stays".into();
            return;
        }
        let work = move |_: &_, _| {
            crate::book_file::forget(&root, keep_drafts).map_err(|e| format!("{e:#}"))
        };
        match spawn_work("forget", work) {
            Ok(job) => {
                self.forgetting = Some(job);
                self.overlay = Overlay::Forget(Forget::Working);
            }
            Err(e) => {
                self.overlay = Overlay::None;
                self.reopen_after_forgetting();
                self.msg = format!("its history stays: {e}");
            }
        }
    }

    /// Open the project anew: its threads start again, and nothing that's on
    /// the screen or can be undone is from before.
    fn reopen_after_forgetting(&mut self) {
        let root = self.project.root.clone();
        if let Err(why) = self.load_book(&root) {
            // It's still open, only without its threads.
            self.book_file = crate::book_file::BookFile::start(&root);
            if crate::installed_session() {
                self.timeline = Some(timeline::Timeline::start(root));
            }
            self.deck.shell.notices.push(&why);
        }
    }

    pub(crate) fn tick_forget(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Some(job) = &self.forgetting {
            let done = match job.result.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(done) => done,
                Err(TryRecvError::Disconnected) => Err("the work stopped".into()),
            };
            self.forgetting = None;
            self.overlay = Overlay::None;
            // Even if reopening fails, Undo must not bring back forgotten words.
            if done.is_ok() || forget::is_under_way(&self.project.root) {
                self.editor.take_history();
                if let Some(other) = &mut self.views.other {
                    other.editor.take_history();
                }
                self.undo_stash.clear();
                self.tree_undo.clear();
                self.tree_redo.clear();
                self.replace_undoable = false;
                self.replace_redoable = false;
                self.pre_snapshotted.clear();
                self.unkept.clear();
            }
            self.reopen_after_forgetting();
            self.msg = match done {
                Ok(()) if forget::drive_has_the_past(&self.project.root) && self.sync_enabled() => {
                    "forgotten on this laptop · Google Drive still has old words, and they go next"
                        .into()
                }
                Ok(()) => "forgotten · the project's history begins here".into(),
                Err(e) if forget::is_under_way(&self.project.root) => {
                    format!(
                        "not all of it is forgotten yet ({e}) · WrOS goes on when the project is opened"
                    )
                }
                Err(e) => format!("its history stays: {e}"),
            };
        }
        self.tick_forget_on_drive(Instant::now());
    }

    fn tick_forget_on_drive(&mut self, now: Instant) {
        use std::sync::mpsc::TryRecvError;
        let on_drive = &mut self.deck.shell.backup.forget;
        if let Some(job) = &on_drive.job {
            let done = match job.result.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(done) => done.is_ok_and(|reply| {
                    reply.get("cleared").and_then(serde_json::Value::as_bool) == Some(true)
                }),
                Err(TryRecvError::Disconnected) => false,
            };
            on_drive.job = None;
            if !done {
                return;
            }
            match forget::drive_is_clear_of(&self.project.root, on_drive.times) {
                Ok(true) => {
                    on_drive.next = None;
                    self.deck.shell.notices.push(
                        "Drive history and linked copies have none of this project's old words. Check separate copies and Drive's bin.",
                    );
                }
                // It was forgotten again meanwhile, so Drive is asked again.
                Ok(false) => on_drive.next = None,
                Err(_) => {}
            }
            return;
        }
        // Looked at now and then: a Forget that was cut off ends in a thread.
        if on_drive.next.is_some_and(|next| now < next)
            || self.forgetting.is_some()
            || !self.sync_enabled()
        {
            return;
        }
        self.deck.shell.backup.forget.next = Some(now + AGAIN);
        let root = self.project.root.clone();
        // Before the look: one that comes in between is asked about again.
        let times = forget::count(&root);
        if !forget::drive_has_the_past(&root) {
            return;
        }
        let backup = &self.deck.shell.backup;
        if !backup.status.google_connected || backup.sync.job.is_some() {
            // Soon again, because it only has to wait for its turn.
            self.deck.shell.backup.forget.next = Some(now + Duration::from_secs(30));
            return;
        }
        let Some((script, env)) = self.drive() else {
            return;
        };
        let request = serde_json::json!({ "op": "forget", "project": root.to_string_lossy() });
        let state = backup.copies.state();
        let work = move |stop: std::sync::Arc<std::sync::atomic::AtomicBool>, _| {
            let reply: serde_json::Value =
                crate::sync_service::run_blocking(&request, Some(script.clone()), &env, &stop)?;
            if reply["cleared"] == true {
                let shelf = crate::drive_shelf::DriveShelf::new(script, env, stop);
                crate::copies::forget_before(&state, &root, times, &shelf)
                    .map_err(|e| format!("{e:#}"))?;
            }
            Ok(reply)
        };
        let on_drive = &mut self.deck.shell.backup.forget;
        on_drive.times = times;
        on_drive.job = crate::backup_service::spawn_with_stop("wros-forget", work).ok();
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "the Trash (3), 1 milestone": only what there is.
fn drafts(past: &Past) -> String {
    let mut all = Vec::new();
    if past.trash > 0 {
        all.push(format!("the Trash ({})", past.trash));
    }
    if past.milestones > 0 {
        all.push(plural(past.milestones, "milestone", "milestones"));
    }
    if past.variants > 0 {
        all.push(plural(past.variants, "scene variant", "scene variants"));
    }
    all.join(", ")
}

pub(super) fn draw_forget(f: &mut Frame, app: &App, area: Rect, t: &Theme) {
    let Overlay::Forget(shown) = &app.overlay else {
        return;
    };
    let width = 74.min(area.width.saturating_sub(2)).max(30);
    let iw = width as usize - 4;
    let dim = Style::default().fg(t.dim);
    let text = Style::default().fg(t.text);
    let mut lines: Vec<Line> = Vec::new();
    let mut end = Vec::new();
    let mut first = None;
    let mut say = |words: &str, style: Style| {
        for l in wrap_to(words, iw) {
            lines.push(Line::from(Span::styled(format!(" {l}"), style)));
        }
    };
    let keys = match shown {
        Forget::First(left) => {
            say(
                "A few things need you first, so that no words go without you:",
                text,
            );
            say("", text);
            for one in left.iter().take(8) {
                say(&format!("· {} {}", one.what, one.why), text);
            }
            if left.len() > 8 {
                say(&format!("and {} more", left.len() - 8), dim);
            }
            "esc close"
        }
        Forget::Ask {
            past,
            keep_drafts,
            typed,
            top,
        } => {
            first = Some(top);
            say(
                "WrOS forgets what this project said before. What it says now stays, every word. This can't be undone.",
                text,
            );
            say("", text);
            let synced = app.sync_enabled();
            let mut goes = vec![if synced {
                "the timeline, here and on Google Drive".to_string()
            } else {
                "the timeline".to_string()
            }];
            if past.dated_copies > 0 {
                goes.push(plural(past.dated_copies, "dated copy", "dated copies"));
            }
            if past.put_aside > 0 {
                goes.push(format!(
                    "{} put aside",
                    plural(past.put_aside, "old file", "old files")
                ));
            }
            if synced {
                goes.push("WrOS-History and earlier linked copies on Google Drive".into());
            }
            let drafts = drafts(past);
            if !*keep_drafts && !drafts.is_empty() {
                goes.push(drafts.clone());
            }
            say(&format!("Goes: {}.", goes.join(", ")), text);
            let mut stays = Vec::new();
            if *keep_drafts && !drafts.is_empty() {
                stays.push(drafts.clone());
            }
            if app.deck.shell.backup.status.configured {
                stays.push("your encrypted backups, the last way back after a mistake".into());
            }
            stays.push("copies and exports you made".into());
            stays.push("an old folder from before the new format".into());
            stays.push(if synced {
                "other computers' copies. Drive keeps deleted files in its bin for 30 days. Earlier versions can stay longer".into()
            } else {
                "anything on Google Drive from when this project synced".into()
            });
            say("", text);
            say(&format!("Stays: {}.", stays.join("; ")), dim);
            if !drafts.is_empty() {
                say("", text);
                let mark = if *keep_drafts { " " } else { "x" };
                say(&format!("[{mark}] Clear {drafts} too"), text);
            }
            say("", text);
            let name = crate::books::title_of_folder(&app.project.root);
            for l in wrap_to(&format!("Type {name} to forget its history:"), iw) {
                end.push(Line::from(Span::styled(format!(" {l}"), text)));
            }
            let accent = Style::default().fg(t.accent);
            let mut row = vec![Span::raw(" ")];
            row.extend(line::spans(typed, None, iw, accent, t));
            end.push(Line::from(row));
            if drafts.is_empty() {
                "↵ forget   esc keep it"
            } else {
                "tab keep or clear the drafts   ↵ forget   esc keep it"
            }
        }
        Forget::Working => {
            say("Forgetting, and checking every word that stays.", text);
            "this takes a moment"
        }
    };
    end.push(Line::from(""));
    let rows = area.height.saturating_sub(2) as usize;
    let mut keys = keys.to_string();
    if let Some(first) = first {
        // What's typed and the keys always show, and the rest moves under them.
        if lines.len() + end.len() + 1 > rows {
            keys.push_str("   ↑↓ read it all");
        }
        end.extend(
            wrap_to(&keys, iw)
                .iter()
                .map(|l| hint_line(&format!(" {l}"), t)),
        );
        let room = rows.saturating_sub(end.len());
        first.set(first.get().min(lines.len().saturating_sub(room)));
        lines = lines.into_iter().skip(first.get()).take(room).collect();
    } else {
        kit::leave_out(&mut lines, rows.saturating_sub(2), t);
        end.push(hint_line(&format!(" {keys}"), t));
    }
    lines.append(&mut end);
    let box_area = centred(area, width, lines.len() as u16 + 2);
    f.render_widget(Clear, box_area);
    let block = pane_block("FORGET HISTORY", true, t);
    let inner = block.inner(box_area);
    f.render_widget(block, box_area);
    f.render_widget(Paragraph::new(lines), inner);
}

#[cfg(test)]
impl App {
    pub(crate) fn incomplete_clear(&mut self) {
        let on_drive = &mut self.deck.shell.backup.forget;
        on_drive.times = forget::count(&self.project.root);
        on_drive.job = Some(
            spawn_work("test-clear", |_, _| {
                Ok(serde_json::json!({"cleared":false}))
            })
            .unwrap(),
        );
        while self.deck.shell.backup.forget.is_running() {
            self.tick_forget();
            std::thread::yield_now();
        }
    }
}
