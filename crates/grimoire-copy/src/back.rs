//! Bringing a copy back.

use crate::manifest::{Held, Kind, Manifest, manifest_parts};
use crate::shelf::{Entry, Mark, Result, Shelf, Trouble};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

/// A copy that is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub manifest: Manifest,
    /// The places of its files that aren't there. The one before it may have
    /// them.
    pub missing: Vec<String>,
}

/// Everything that is there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Looked {
    /// By kind and title, and of each project the newest first.
    pub found: Vec<Found>,
    /// The folder of a copy that can't be used, and why.
    pub refused: Vec<(String, Trouble)>,
}

/// Which copies are there?
pub fn look(shelf: &dyn Shelf) -> Result<Looked> {
    let mut out = Looked::default();
    for kind in Kind::ALL {
        let mut folders: BTreeMap<String, BTreeMap<String, Vec<Entry>>> = BTreeMap::new();
        for entry in shelf.list(kind.dir())? {
            if let Some((id, at)) = entry.name.split_once('/')
                && let Ok(folder) = kind.folder(id)
            {
                let at = at.to_string();
                folders
                    .entry(folder)
                    .or_default()
                    .entry(at)
                    .or_default()
                    .push(entry);
            }
        }
        for (folder, files) in folders {
            for (at, entries) in &files {
                let Some(entry) = entries.last() else {
                    continue;
                };
                let Some((device, name)) = at.split_once('/') else {
                    continue;
                };
                if manifest_parts(name).is_none() {
                    continue;
                }
                match Manifest::get(shelf, &folder, device, name, entry.size) {
                    Ok(manifest) => {
                        let gone = |f: &&Held| {
                            !files
                                .get(&f.at)
                                .is_some_and(|all| all.iter().any(|e| e.size == f.size))
                        };
                        let missing = manifest.files.iter().filter(gone);
                        out.found.push(Found {
                            missing: missing.map(|f| f.name.clone()).collect(),
                            manifest,
                        });
                    }
                    Err(e @ (Trouble::Damaged(_) | Trouble::Newer)) => {
                        out.refused.push((format!("{folder}/{device}"), e));
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    }
    // A clock can go back. Keep the newest date seen so far on each
    // device for sorting across devices, without changing the date shown.
    out.found.sort_by_key(|f| f.manifest.number);
    let mut clocks = BTreeMap::new();
    let mut dated: Vec<_> = out
        .found
        .into_iter()
        .map(|f| {
            let m = &f.manifest;
            let date = clocks
                .entry((m.kind, m.id.clone(), m.device.id.clone()))
                .or_insert_with(String::new);
            if *date < m.time {
                date.clone_from(&m.time);
            }
            (date.clone(), f)
        })
        .collect();
    dated.sort_by(|(ta, a), (tb, b)| {
        let (a, b) = (&a.manifest, &b.manifest);
        (a.kind, &a.id, b.book, tb, b.number).cmp(&(b.kind, &b.id, a.book, ta, a.number))
    });
    // Each group takes its newest title, even if earlier copies had another.
    let mut titles = BTreeMap::new();
    for (_, f) in &dated {
        let m = &f.manifest;
        titles
            .entry((m.kind, m.id.clone()))
            .or_insert_with(|| m.title.clone());
    }
    dated.sort_by_key(|(_, f)| {
        let m = &f.manifest;
        (m.kind, &titles[&(m.kind, m.id.clone())])
    });
    out.found = dated.into_iter().map(|(_, f)| f).collect();
    Ok(out)
}

/// Get every file of a copy into a new folder, and check each. Says which ones
/// aren't what they were; those aren't there. `step` hears of each file before
/// it's fetched, and can stop.
pub fn fetch(
    shelf: &dyn Shelf,
    copy: &Manifest,
    into: &Path,
    step: &mut dyn FnMut(&Held) -> bool,
) -> Result<Vec<(String, Trouble)>> {
    let here = |e: std::io::Error| Trouble::Here(format!("{}: {e}", into.display()));
    crate::manifest::places(copy.files.iter().map(|file| file.name.as_str()))?;
    // A new one: nothing in it can lead anywhere else.
    fs::create_dir(into).map_err(here)?;
    let folder = copy.kind.folder(&copy.id)?;
    let mut bad = Vec::new();
    for file in &copy.files {
        if !step(file) {
            return Err(Trouble::Stopped);
        }
        let to = into.join(&file.name);
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir).map_err(here)?;
        }
        let got = shelf
            .get_matching(
                &format!("{folder}/{}", file.at),
                file.size,
                &to,
                Some(&file.sha256),
            )
            .and_then(|()| Mark::of(&to));
        let why = match got {
            Ok(mark) if (mark.size, &mark.sha256) == (file.size, &file.sha256) => continue,
            Ok(_) => Trouble::Damaged("it isn't what it was".into()),
            Err(e @ Trouble::Damaged(_)) => e,
            Err(e) => return Err(e),
        };
        match fs::remove_file(&to) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(here(e)),
            _ => bad.push((file.name.clone(), why)),
        }
    }
    Ok(bad)
}
