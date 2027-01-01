#![warn(clippy::print_stdout, clippy::print_stderr)]

//! Grimoire's heart: the book on disk, and everything that reads or changes it.
//!
//! No terminal, no windows, no audio — nothing here knows how it is being
//! shown. That is what lets the same code back the terminal app on a desktop
//! and an Android app on a phone, with the book itself staying plain Markdown
//! either way.

pub mod accounting;
pub mod alike;
pub mod atomic;
pub mod book_copy;
pub mod challenges;
pub mod citations;
pub mod clean;
pub mod cloud;
pub mod codex;
pub mod cork;
pub mod create;
pub mod days;
pub mod diagnostics;
#[cfg(test)]
mod dice;
pub mod documents;
pub mod editor;
pub mod epub;
pub mod epub_names;
pub mod export;
pub mod export_print;
mod front;
pub mod history;
pub mod import;
pub mod journal;
pub mod letters;
pub mod lexicon;
pub mod made;
pub mod manuscript;
pub mod measure;
pub mod merge;
mod moving;
pub mod names;
pub mod notes;
pub mod novel_toml;
pub mod old_words;
pub mod paths;
pub mod pdf;
pub mod pictures;
pub mod pins;
pub mod productivity;
pub mod project;
pub mod project_files;
pub mod projects_shelf;
pub mod prose;
pub mod prose_metrics;
pub mod prose_tools;
pub mod recovery;
mod rename;
pub mod resume;
pub mod revision;
#[cfg(test)]
mod same_mistakes_tests;
pub mod search;
pub mod sessions;
pub mod settings;
pub mod shelf;
pub mod sources;
pub mod spark;
pub mod spell;
pub mod statefile;
pub mod submission;
pub mod sync;
pub mod timeline;
pub mod titles;
pub mod typeset;
pub mod typst_shades;
pub mod typst_text;

pub mod tutorial;
pub mod workflow;
pub mod workspaces;

pub mod voice_profile;

pub mod review_notes;
pub mod review_queue;

pub mod annotations;
pub mod continuity;
pub mod footnote_context;
pub mod footnotes;
pub mod milestones;
pub mod preflight;
pub mod speech;
mod story_state;

pub mod knowledge;

/// A setting from the environment: `WROS_<name>`, or the older
/// `WRITINGDECK_<name>` when only that one is set.
pub fn env_setting(name: &str) -> Option<std::ffi::OsString> {
    std::env::var_os(format!("WROS_{name}"))
        .or_else(|| std::env::var_os(format!("WRITINGDECK_{name}")))
}

pub use unicode_segmentation;
pub use unicode_width;
