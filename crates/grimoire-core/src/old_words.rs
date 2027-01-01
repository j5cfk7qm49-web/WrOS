//! Editing notes, character knowledge and pins remember passages as they were.
//! *Forget history* takes the words out of them that the project doesn't say
//! any more. What the writer says in a note now stays.
use crate::{knowledge, pins, review_notes, statefile};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::path::Path;

/// The files it can change.
pub const FILES: [&str; 3] = [
    review_notes::PATH,
    knowledge::PATH,
    ".grimoire/writingdeck/pins.json",
];
/// What a note is about once its passage has been forgotten.
const FORGOTTEN: &str = "(forgotten passage)";

/// `texts` is all the project says now, by file. Without `write` this only
/// finds out whether it can be done.
pub fn forget(root: &Path, texts: &BTreeMap<String, String>, write: bool) -> Result<()> {
    let texts: BTreeMap<&str, String> = (texts.iter())
        .map(|(at, text)| (at.as_str(), text.replace("\r\n", "\n")))
        .collect();
    let said = |words: &str| texts.values().any(|text| text.contains(words));

    let path = Path::new(knowledge::PATH);
    if statefile::read(root, path)?.is_some() {
        let mut store = knowledge::Knowledge::load(root).context("reading character knowledge")?;
        if write && store.value.entries.iter().any(|e| !e.previous.is_empty()) {
            store.update(|all| {
                all.entries.iter_mut().for_each(|e| e.previous.clear());
                Ok(())
            })?;
        }
    }

    let path = Path::new(review_notes::PATH);
    if statefile::read(root, path)?.is_some() {
        let default = review_notes::ReviewNotes::default();
        let mut store =
            statefile::Store::load(root, path, default).context("reading the editing notes")?;
        let mut next = store.value.clone();
        for doc in &mut next.documents {
            doc.previous_paths.clear();
        }
        for note in &mut next.notes {
            note.previous.clear();
            let doc = next.documents.iter();
            let doc = doc.clone().find(|d| d.id == note.current.document_id);
            let text = doc.and_then(|d| texts.get(d.path.as_str()));
            let anchor = &mut note.current.anchor;
            // The words around it can be older than the passage.
            let around = format!("{}{}{}", anchor.prefix, anchor.quote, anchor.suffix);
            if text.is_some_and(|t| t.contains(&around)) {
                continue;
            }
            if !said(&anchor.quote) {
                anchor.quote = FORGOTTEN.into();
            }
            anchor.prefix.clear();
            anchor.suffix.clear();
        }
        if write && next != store.value {
            store.update(|all| {
                *all = next;
                Ok(())
            })?;
        }
    }

    let mut store = pins::Store::load(root).context("reading the pins")?;
    let old = |pin: &pins::Pin| match &pin.anchor {
        Some(pins::Anchor::Heading { text } | pins::Anchor::Quote { text }) => !said(text),
        None => false,
    };
    if write && store.state.pins.iter().any(old) {
        store.update(|all| {
            for pin in all.pins.iter_mut().filter(|pin| old(pin)) {
                pin.anchor = None;
            }
            Ok(())
        })?;
    }
    Ok(())
}
