//! The rows about the complete copies on Google Drive: keeping one, and bringing
//! one back. `src/app/drive_copies.rs` does what they ask for.

use super::{App, Choice, Entry};
use crate::bring_back::size;
use grimoire_copy::{Found, Kind};

impl App {
    /// The rows of the Backups page.
    pub(super) fn copy_rows(&self) -> Vec<Entry> {
        let copies = &self.deck.shell.backup.copies;
        if !copies.agreed() {
            let room = match copies.room() {
                Some(room) if room.more => format!(
                    "That is at least {} on Google Drive. Some folders can't be read.",
                    size(room.bytes)
                ),
                Some(room) => format!("That is about {} on Google Drive now.", size(room.bytes)),
                None => "Adding up how much room that takes…".into(),
            };
            return vec![
                Entry::new(
                    "Keep a complete copy of everything on Google Drive",
                    Choice::CopiesAgree(true),
                ),
                Entry::info("All your projects and Commonplace, ready for another laptop."),
                Entry::info(
                    "The copy is not encrypted: anyone in your Google account can read it.",
                ),
                Entry::info(room),
            ];
        }
        let mut rows = vec![Entry::info(format!("Complete copy: {}", copies.line()))];
        rows.push(if copies.is_running() {
            Entry::info("A copy is running.")
        } else {
            Entry::new("Copy everything now", Choice::CopiesNow)
        });
        rows.push(Entry::new(
            "Stop keeping a complete copy",
            Choice::CopiesAgree(false),
        ));
        rows.extend(copies.left().into_iter().map(Entry::info));
        rows
    }

    /// The rows of *Bring back from Google Drive*.
    pub(super) fn bring_back_rows(&self) -> Vec<Entry> {
        let backup = &self.deck.shell.backup;
        if !backup.status.google_connected {
            return vec![Entry::info(
                "Link Google Drive first, on the Google Drive page.",
            )];
        }
        let back = &backup.back;
        let mut rows = Vec::new();
        if back.is_busy() {
            rows.extend(back.line().map(Entry::info));
            rows.push(Entry::new("Stop", Choice::BringBackStop));
        } else {
            rows.push(Entry::info(
                "A project comes into a new folder. Nothing on this laptop is written over.",
            ));
            let label = if back.there.is_some() {
                "Look again"
            } else {
                "See which copies are on Google Drive"
            };
            rows.push(Entry::new(label, Choice::BringBackLook));
        }
        if let Some((n, bytes)) = back.still_there() {
            let files = if n == 1 { "file" } else { "files" };
            rows.push(Entry::info(format!(
                "Commonplace: {n} {files} still on Google Drive, {}",
                size(bytes)
            )));
        }
        if let Some(there) = &back.there {
            for (n, found) in there.found.iter().enumerate() {
                let label = copy_label(found);
                rows.push(if back.is_busy() {
                    Entry::info(label)
                } else {
                    Entry::new(label, Choice::BringBack(n))
                });
            }
            for (folder, why) in &there.refused {
                rows.push(Entry::info(format!("{folder}: {why}")));
            }
        }
        rows
    }
}

/// `The Lamp · 24 December 2026, 18:05 · 3 MB · from wren-laptop`.
fn copy_label(found: &Found) -> String {
    let copy = &found.manifest;
    let title = match copy.kind {
        Kind::Project => copy.title.as_str(),
        Kind::Brain => "Commonplace",
    };
    let time = chrono::DateTime::parse_from_rfc3339(&copy.time).map_or_else(
        |_| copy.time.clone(),
        |t| {
            let here = t.with_timezone(&chrono::Local);
            here.format("%-d %B %Y, %H:%M").to_string()
        },
    );
    let lacks = found.missing.len() + copy.waiting.len();
    let lacks = match lacks {
        0 => String::new(),
        1 => " · 1 file isn't there".into(),
        n => format!(" · {n} files aren't there"),
    };
    let (size, from) = (size(copy.size()), &copy.device.name);
    format!("{title} · {time} · {size} · from {from}{lacks}")
}
