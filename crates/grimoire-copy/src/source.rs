//! What goes into a copy, and knowing it again without reading it.

use crate::manifest::Waiting;
use crate::shelf::{Mark, Result, Trouble};
use grimoire_core::sync::{Stat, settled};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// A file for the copy.
#[derive(Debug, Clone)]
pub struct Source {
    /// Its name in the copy.
    pub name: String,
    pub what: What,
    /// If only this device writes it, a name for it, like `book.wros`. These
    /// go first, and there's no copy without them.
    pub own: Option<String>,
    /// The checksum it has to have, and its size if that's known. If there is
    /// a good one already, this one isn't looked at.
    pub must: Option<(String, Option<u64>)>,
}

#[derive(Debug, Clone)]
pub enum What {
    /// This file. It must not change while it's sent.
    File(PathBuf),
    /// Small files in one, each by its place: a thousand of them would take
    /// thousands of requests.
    Pack {
        members: Vec<PackMember>,
        limit: Option<u64>,
    },
}

#[derive(Debug, Clone)]
pub struct PackMember {
    pub name: String,
    pub root: PathBuf,
    pub relative: PathBuf,
}

impl PackMember {
    fn open(&self) -> anyhow::Result<File> {
        use grimoire_core::book_copy::{open_regular, project_folder};
        let filename = self
            .relative
            .file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let parent = self
            .relative
            .parent()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let (_held, pinned) = project_folder(&self.root, parent)?;
        open_regular(&pinned.join(filename))
    }
}

/// A source as one file on this computer.
pub(crate) struct Ready {
    pub mark: Mark,
    pub path: PathBuf,
    /// What couldn't be read.
    pub lost: Vec<Waiting>,
}

impl Source {
    /// How its files are now, or `None` if that can't tell a change.
    fn stats(&self) -> Option<Vec<Input>> {
        match &self.what {
            What::File(path) => Some(vec![Input::read(None, path)?]),
            What::Pack { members, .. } => members
                .iter()
                .map(|member| {
                    let meta = member.open().ok()?.metadata().ok()?;
                    Some(Input {
                        member: Some(member.name.clone()),
                        path: member.root.join(&member.relative),
                        stat: settled(Some(Stat {
                            len: meta.len(),
                            modified: meta.modified().ok(),
                        }))?,
                    })
                })
                .collect(),
        }
    }

    pub(crate) fn ready(&self, dir: &Path) -> Result<Ready> {
        let (members, limit) = match &self.what {
            What::File(path) => {
                return Ok(Ready {
                    mark: Mark::of(path)?,
                    path: path.clone(),
                    lost: Vec::new(),
                });
            }
            What::Pack { members, limit } => (members, *limit),
        };
        let path = dir.join("pack.zip");
        let shut = |e: String| Trouble::Here(format!("{} can't be made: {e}", self.name));
        let file = File::create(&path).map_err(|e| shut(e.to_string()))?;
        let mut zip = zip::ZipWriter::new(file);
        // The same files always make the same pack, so it isn't sent again.
        let how = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default())
            .unix_permissions(0o600)
            .large_file(limit.is_none());
        let mut lost = Vec::new();
        for member in members {
            let open = || -> anyhow::Result<_> {
                let mut file = member.open()?;
                let mut bytes = Vec::new();
                if let Some(limit) = limit {
                    (&mut file)
                        .take(limit.saturating_add(1))
                        .read_to_end(&mut bytes)?;
                    anyhow::ensure!(bytes.len() as u64 <= limit, "too big for this copy");
                }
                Ok((file, bytes))
            };
            let (mut file, bytes) = match open() {
                Ok(opened) => opened,
                Err(e) if self.own.is_some() => return Err(shut(e.to_string())),
                Err(e) => {
                    lost.push(Waiting {
                        name: member.name.clone(),
                        why: Some(e.to_string()),
                    });
                    continue;
                }
            };
            zip.start_file(member.name.as_str(), how)
                .map_err(|e| shut(e.to_string()))?;
            if limit.is_some() {
                zip.write_all(&bytes).map_err(|e| shut(e.to_string()))?;
            } else {
                io::copy(&mut file, &mut zip).map_err(|e| shut(e.to_string()))?;
            }
        }
        zip.finish().map_err(|e| shut(e.to_string()))?;
        Ok(Ready {
            mark: Mark::of(&path)?,
            path,
            lost,
        })
    }
}

#[derive(PartialEq, Eq)]
struct Input {
    member: Option<String>,
    path: PathBuf,
    stat: Stat,
}

impl Input {
    fn read(member: Option<&str>, path: &Path) -> Option<Self> {
        Some(Self {
            member: member.map(str::to_owned),
            path: path.to_path_buf(),
            stat: settled(Stat::of(path))?,
        })
    }
}

/// Resolve only roots chosen by the app. The Drive helper checks each
/// descendant it opens and still refuses links inside the project.
pub(crate) fn copy_root(path: &Path) -> Result<PathBuf> {
    fs::canonicalize(path).map_err(|e| Trouble::Here(format!("{}: {e}", path.display())))
}

/// One text for how all these files are, by their sizes and times.
pub(crate) fn stamp_files(all: impl Iterator<Item = (PathBuf, String)>) -> String {
    let mut text = String::new();
    for (path, at) in all {
        let time = |m: fs::Metadata| {
            let since = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
            Some((m.len(), since.as_nanos()))
        };
        let now = fs::symlink_metadata(path).ok().and_then(time);
        text.push_str(&format!("{at:?} {now:?}\n"));
    }
    Mark::of_bytes(text.as_bytes()).sha256
}

/// Files that were read before. One that didn't change isn't read again.
#[derive(Default)]
pub struct Marks(HashMap<String, (Vec<Input>, Mark)>);

impl Marks {
    pub(crate) fn known(&self, source: &Source) -> Option<Mark> {
        let (stats, mark) = self.0.get(&source.name)?;
        (source.stats()? == *stats).then(|| mark.clone())
    }

    /// Make it ready, and know it next time.
    pub(crate) fn ready(&mut self, source: &Source, dir: &Path) -> Result<Ready> {
        let before = source.stats();
        let ready = source.ready(dir)?;
        self.0.remove(&source.name);
        if let Some(stats) = before.filter(|_| ready.lost.is_empty()) {
            let new = (stats, ready.mark.clone());
            self.0.insert(source.name.clone(), new);
        }
        Ok(ready)
    }
}
