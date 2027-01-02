//! What a copy says of itself, and which names it may use.

use crate::device::Device;
use crate::shelf::{Entry, Mark, Result, Shelf, Trouble};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;

/// What this version writes. A later one is refused, and left alone.
pub const FORMAT: u32 = 1;
/// The biggest manifest that is read.
pub(crate) const MOST: u64 = 32 * 1024 * 1024;
/// The folder for files that are the same whichever device sent them.
pub(crate) const FILES: &str = "files";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Project,
    Brain,
}

impl Kind {
    pub(crate) const ALL: [Kind; 2] = [Kind::Project, Kind::Brain];

    pub(crate) fn dir(self) -> &'static str {
        match self {
            Kind::Project => "projects",
            Kind::Brain => "brain",
        }
    }

    /// Where the copies of one project or library are.
    pub(crate) fn folder(self, id: &str) -> Result<String> {
        plain(id)?;
        Ok(format!("{}/{id}", self.dir()))
    }
}

/// One copy: what it is of, and every file in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub device: Device,
    /// One more than the copy before it.
    pub number: u64,
    /// How often the project's past was forgotten. An older copy can't bring
    /// it back.
    #[serde(default)]
    pub book: u64,
    pub time: String,
    pub wros: String,
    pub files: Vec<Held>,
    /// What belongs to it and wasn't sent yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<Waiting>,
}

/// A file of a copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    /// Its place in what was copied.
    pub name: String,
    /// Its name in the folder of the copies.
    pub at: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl Manifest {
    /// The bytes behind it. `folder` and `device` are where it was found.
    pub(crate) fn read(bytes: &[u8], folder: &str, device: &str) -> Result<Manifest> {
        #[derive(Deserialize)]
        struct Format {
            format: u32,
        }
        let bad = |why: &str| Trouble::Damaged(format!("the list of what's in this copy {why}"));
        let format = serde_json::from_slice::<Format>(bytes).map_err(|_| bad("can't be read"))?;
        if format.format > FORMAT {
            return Err(Trouble::Newer);
        }
        let out: Manifest = serde_json::from_slice(bytes).map_err(|_| bad("can't be read"))?;
        if out.kind.folder(&out.id)? != folder || out.device.id != device {
            return Err(bad("belongs to another one"));
        }
        let mut total = 0u64;
        for file in &out.files {
            total = total
                .checked_add(file.size)
                .ok_or_else(|| bad("is too large"))?;
            let at = file.at.split_once('/').filter(|(dir, name)| {
                (*dir == FILES || *dir == device) && is_plain(name) && name.contains(&file.sha256)
            });
            if at.is_none() || !is_sum(&file.sha256) {
                return Err(bad("names a file that isn't part of it"));
            }
        }
        places(out.files.iter().map(|f| f.name.as_str()))?;
        Ok(out)
    }

    /// Get it from where it's kept. There can be several with its name.
    pub(crate) fn get(
        shelf: &dyn Shelf,
        folder: &str,
        device: &str,
        name: &str,
        there: &[Entry],
    ) -> Result<Manifest> {
        // The beginning of its own checksum is in its name.
        let mark = manifest_parts(name).map(|(_, mark)| mark);
        let good =
            |e: &&Entry| (e.sha256.as_deref().zip(mark)).is_some_and(|(s, m)| s.starts_with(m));
        let one = there.iter().find(good);
        if let Some(one) = one {
            return Self::get_one(shelf, folder, device, name, one.size, one.sha256.as_deref());
        }
        // Without checksums any of them can be the good one.
        let mut sizes: Vec<_> = there.iter().rev().map(|e| e.size).collect();
        sizes.dedup();
        let mut wrong = None;
        for size in sizes {
            let sum = mark.filter(|_| size > 0);
            match Self::get_one(shelf, folder, device, name, size, sum) {
                Err(e @ Trouble::Damaged(_)) => wrong = wrong.or(Some(e)),
                done => return done,
            }
        }
        Err(wrong.unwrap_or_else(|| Trouble::Damaged("it isn't there".into())))
    }

    fn get_one(
        shelf: &dyn Shelf,
        folder: &str,
        device: &str,
        name: &str,
        size: u64,
        sum: Option<&str>,
    ) -> Result<Manifest> {
        let mark = manifest_parts(name).map(|(_, mark)| mark);
        let too_big = || Trouble::Damaged("the list of a copy is too big".into());
        if size > MOST {
            return Err(too_big());
        }
        let dir = tempfile::tempdir().map_err(|e| Trouble::Here(e.to_string()))?;
        let to = dir.path().join("copy.json");
        shelf.get_matching(&format!("{folder}/{device}/{name}"), size, &to, sum)?;
        let here = |e: std::io::Error| Trouble::Here(e.to_string());
        // What arrived can be bigger than what was listed.
        if fs::metadata(&to).map_err(here)?.len() > MOST {
            return Err(too_big());
        }
        let bytes = fs::read(&to).map_err(here)?;
        if mark.is_none_or(|mark| !Mark::of_bytes(&bytes).sha256.starts_with(mark)) {
            let why = "the list of what's in this copy is damaged";
            return Err(Trouble::Damaged(why.into()));
        }
        let manifest = Manifest::read(&bytes, folder, device)?;
        if manifest_parts(name).map(|(number, _)| number) != Some(manifest.number) {
            return Err(Trouble::Damaged("the list has another copy number".into()));
        }
        Ok(manifest)
    }

    /// How much there is to get.
    pub fn size(&self) -> u64 {
        self.files
            .iter()
            .map(|f| f.size)
            .fold(0, u64::saturating_add)
    }
}

pub(crate) fn manifest_name(number: u64, mark: &Mark) -> String {
    format!("copy-{number:08}-{}.json", &mark.sha256[..16])
}

/// The number and the mark in the name of a manifest.
pub(crate) fn manifest_parts(name: &str) -> Option<(u64, &str)> {
    let rest = name.strip_prefix("copy-")?.strip_suffix(".json")?;
    let (number, mark) = rest.split_once('-')?;
    let good = mark.len() == 16 && mark.bytes().all(|b| b.is_ascii_hexdigit());
    good.then_some((number.parse().ok()?, mark))
}

pub(crate) fn is_sum(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A name that is safe anywhere, for a folder or a file of the copies.
pub(crate) fn is_plain(s: &str) -> bool {
    let fine = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    (1..=200).contains(&s.len()) && !s.starts_with('.') && s.bytes().all(fine) && s != FILES
}

pub(crate) fn plain(s: &str) -> Result<()> {
    if is_plain(s) {
        return Ok(());
    }
    Err(Trouble::Damaged(format!("{s:?} isn't an ID of WrOS")))
}

/// Places inside a folder, each once, and none inside another file.
pub(crate) fn places<'a>(names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut all = BTreeSet::new();
    for name in names {
        let bad = |p: &str| matches!(p, "" | "." | "..") || p.contains('\0');
        if name.split('/').any(bad) || !all.insert(name) {
            return Err(Trouble::Damaged(format!("{name:?} can't be in a copy")));
        }
    }
    for name in &all {
        let mut above = *name;
        while let Some((dir, _)) = above.rsplit_once('/') {
            if all.contains(dir) {
                return Err(Trouble::Damaged(format!("{dir:?} is a file and a folder")));
            }
            above = dir;
        }
    }
    Ok(())
}
