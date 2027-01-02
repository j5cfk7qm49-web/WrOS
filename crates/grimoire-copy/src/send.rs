//! Making a copy.

use crate::device::Device;
use crate::manifest::{
    FILES, FORMAT, Held, Kind, Manifest, Waiting, is_sum, manifest_name, manifest_parts, places,
    plain,
};
use crate::shelf::{Entry, Mark, Result, Shelf, Trouble};
use crate::source::{Marks, Source, copy_root};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const README: &str = "\
These folders are WrOS's complete copies of your projects and of Brain.

They aren't encrypted: whoever can open this folder can read them.

To bring one back, open WrOS on any computer, sign in to this Google account,
and choose Bring back from Drive. Please don't rename or change anything in
here. WrOS checks every file, and won't use one that isn't what it was.
";

/// Something to copy.
#[derive(Debug, Clone)]
pub struct Outgoing {
    pub kind: Kind,
    pub id: String,
    pub title: String,
    pub device: Device,
    pub book: u64,
    pub time: String,
    pub wros: String,
    /// The highest number already reserved by this device, even if the upload
    /// did not answer. A place may be slow to say what it has.
    pub last: u64,
    pub files: Vec<Source>,
    /// What stays out, and why.
    pub left: Vec<Waiting>,
}

/// What became of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub number: u64,
    pub uploaded: usize,
    pub bytes: u64,
    pub waiting: Vec<Waiting>,
    /// The copy is complete, but old files are still there.
    pub untidy: Option<Trouble>,
}

/// Say at the top what these folders are.
pub fn explain(shelf: &dyn Shelf) -> Result<()> {
    let here = |e: std::io::Error| Trouble::Here(e.to_string());
    let dir = tempfile::tempdir().map_err(here)?;
    let from = copy_root(dir.path())?.join("Read me.txt");
    fs::write(&from, README).map_err(here)?;
    shelf.put(&from, "Read me.txt", &Mark::of_bytes(README.as_bytes()))
}

/// What is in the folder of a project's copies.
struct There<'a> {
    shelf: &'a dyn Shelf,
    folder: String,
    files: BTreeMap<String, Vec<Entry>>,
    verified: BTreeMap<(String, u64, String), bool>,
}

impl There<'_> {
    /// Can the restore path find the right bytes?
    fn has(&mut self, at: &str, mark: &Mark) -> Result<bool> {
        let Some(all) = self.files.get(at) else {
            return Ok(false);
        };
        let possible = |e: &Entry| {
            e.size == mark.size && e.sha256.as_ref().is_none_or(|sum| *sum == mark.sha256)
        };
        if all.iter().all(|e| possible(e) && e.sha256.is_some()) {
            return Ok(true);
        }
        // The duplicate reader can split concatenated files only at known,
        // positive sizes. For zero bytes, every candidate must be empty.
        if !all.iter().any(possible) || mark.size == 0 && !all.iter().all(possible) {
            return Ok(false);
        }
        let key = (at.to_string(), mark.size, mark.sha256.clone());
        if let Some(&verified) = self.verified.get(&key) {
            return Ok(verified);
        }
        let here = |e: std::io::Error| Trouble::Here(e.to_string());
        let dir = tempfile::tempdir().map_err(here)?;
        let to = copy_root(dir.path())?.join("check");
        let verified = match self.shelf.get_matching(
            &format!("{}/{at}", self.folder),
            mark.size,
            &to,
            Some(&mark.sha256),
        ) {
            Ok(()) => Mark::of(&to)? == *mark,
            Err(Trouble::Damaged(_)) => false,
            Err(e) => return Err(e),
        };
        self.verified.insert(key, verified);
        Ok(verified)
    }

    /// The mark of a file named by this checksum, if a good one is there.
    fn good(&mut self, (sum, size): &(String, Option<u64>)) -> Result<Option<Mark>> {
        let at = format!("{FILES}/{sum}");
        let candidates = self.files.get(&at).into_iter().flatten();
        let sizes: BTreeSet<_> = candidates
            .filter_map(|e| {
                (size.is_none_or(|n| n == e.size) && e.sha256.as_ref().is_none_or(|sha| sha == sum))
                    .then_some(e.size)
            })
            .collect();
        for size in sizes {
            let mark = Mark {
                size,
                sha256: sum.clone(),
            };
            if self.has(&at, &mark)? {
                return Ok(Some(mark));
            }
        }
        Ok(None)
    }

    fn put(&mut self, source: &Path, at: &str, mark: &Mark) -> Result<()> {
        // There can be one that isn't right, or two of them.
        let there = self.files.get(at).map_or(0, Vec::len);
        let others = there.saturating_sub(1);
        let name = format!("{}/{at}", self.folder);
        // What was found out about the one before says nothing about this one.
        self.verified.retain(|(of, ..), _| of != at);
        self.shelf.put_over(source, &name, mark, others)?;
        let entry = Entry {
            name: at.to_string(),
            size: mark.size,
            sha256: Some(mark.sha256.clone()),
        };
        self.files.insert(at.to_string(), vec![entry]);
        Ok(())
    }

    /// What is there now: another laptop may have sent or deleted something.
    fn look_again(&mut self) -> Result<()> {
        let mut files: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
        for entry in self.shelf.list(&self.folder)? {
            files.entry(entry.name.clone()).or_default().push(entry);
        }
        self.files = files;
        Ok(())
    }

    fn delete(&mut self, at: &str) -> Result<()> {
        for _ in 0..self.files.get(at).map_or(0, Vec::len) {
            self.shelf.delete(&format!("{}/{at}", self.folder))?;
        }
        self.files.remove(at);
        Ok(())
    }

    /// The manifests of all devices, or of one: device and name.
    fn manifests(&self) -> Vec<(String, String)> {
        let parts = self.files.keys().filter_map(|at| at.split_once('/'));
        parts
            .filter(|(_, name)| manifest_parts(name).is_some())
            .map(|(device, name)| (device.to_string(), name.to_string()))
            .collect()
    }

    fn manifest(&self, device: &str, name: &str) -> Result<Manifest> {
        let there = self.files.get(&format!("{device}/{name}"));
        let there = there.map_or(&[][..], Vec::as_slice);
        Manifest::get(self.shelf, &self.folder, device, name, there)
    }
}

/// The name of a file only this device writes, with its checksum in it.
fn own_name(label: &str, sum: &str) -> String {
    match label.rsplit_once('.') {
        Some((stem, end)) => format!("{stem}-{sum}.{end}"),
        None => format!("{label}-{sum}"),
    }
}

/// Is this a name that [`own_name`] made?
fn is_own_name(name: &str) -> bool {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.rsplit_once('-').is_some_and(|(_, sum)| is_sum(sum))
}

/// Copy it. What is there already isn't sent again, so one that was cut off
/// goes on where it stopped.
///
/// Before each file that may wait, `go_on` is asked. After a no, the copy is
/// finished without the rest, and says what is waiting.
pub fn send(
    shelf: &dyn Shelf,
    out: &Outgoing,
    marks: &mut Marks,
    go_on: &mut dyn FnMut() -> bool,
) -> Result<Sent> {
    send_recording(shelf, out, marks, go_on, &mut |_| Ok(()))
}

/// Reserve the number on this computer before publishing its manifest.
pub fn send_recording(
    shelf: &dyn Shelf,
    out: &Outgoing,
    marks: &mut Marks,
    go_on: &mut dyn FnMut() -> bool,
    reserve: &mut dyn FnMut(u64) -> Result<()>,
) -> Result<Sent> {
    let folder = out.kind.folder(&out.id)?;
    let device = out.device.id.as_str();
    plain(device)?;
    places(out.files.iter().map(|f| f.name.as_str()))?;
    let mut files: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
    for entry in shelf.list(&folder)? {
        files.entry(entry.name.clone()).or_default().push(entry);
    }
    let mut there = There {
        shelf,
        folder,
        files,
        verified: BTreeMap::new(),
    };

    // The copies this device made before, the newest first.
    let mut before = Vec::new();
    let mut last = out.last;
    for (_, name) in there.manifests().into_iter().filter(|m| m.0 == device) {
        match there.manifest(device, &name) {
            Ok(one) if one.book > out.book => {
                return Err(Trouble::Here(
                    "This project is older than the copy on Drive.".into(),
                ));
            }
            Ok(one) => {
                last = last.max(one.number);
                before.push((name, Some(one)));
            }
            Err(Trouble::Damaged(_)) => before.push((name, None)),
            Err(e) => return Err(e),
        }
    }
    before.sort_by_key(|(name, one)| {
        let number = manifest_parts(name).map_or(0, |(number, _)| number);
        std::cmp::Reverse((one.is_some(), number))
    });

    let mut new = Manifest {
        format: FORMAT,
        kind: out.kind,
        id: out.id.clone(),
        title: out.title.clone(),
        device: out.device.clone(),
        number: last,
        book: out.book,
        time: out.time.clone(),
        wros: out.wros.clone(),
        files: Vec::new(),
        waiting: out.left.clone(),
    };
    let packs = tempfile::tempdir().map_err(|e| Trouble::Here(e.to_string()))?;
    let pack_root = copy_root(packs.path())?;
    let (mut uploaded, mut bytes, mut later) = (0, 0, false);
    let (own, rest): (Vec<_>, Vec<_>) = out.files.iter().partition(|f| f.own.is_some());
    for source in own.into_iter().chain(rest) {
        let mut one = || -> Result<Option<Held>> {
            let place = |mark: &Mark| match &source.own {
                Some(label) => format!("{device}/{}", own_name(label, &mark.sha256)),
                None => format!("{FILES}/{}", mark.sha256),
            };
            let there_is = source
                .must
                .as_ref()
                .map(|must| there.good(must))
                .transpose()?
                .flatten();
            let known = there_is.or_else(|| {
                marks.known(source).filter(|mark| {
                    source
                        .must
                        .as_ref()
                        .is_none_or(|(sum, _)| *sum == mark.sha256)
                })
            });
            let known = match known {
                Some(mark) if there.has(&place(&mark), &mark)? => Some(mark),
                _ => None,
            };
            let mark = match known {
                Some(mark) => mark,
                None => {
                    later = later || source.own.is_none() && !go_on();
                    if later {
                        return Ok(None);
                    }
                    let ready = marks.ready(source, &pack_root)?;
                    let must = source.must.as_ref();
                    if must.is_some_and(|(sum, _)| *sum != ready.mark.sha256) {
                        return Err(Trouble::Here("it's damaged on this computer".into()));
                    }
                    let at = place(&ready.mark);
                    if !there.has(&at, &ready.mark)? {
                        there.put(&ready.path, &at, &ready.mark)?;
                        uploaded += 1;
                        bytes += ready.mark.size;
                    }
                    new.waiting.extend(ready.lost);
                    ready.mark
                }
            };
            let at = place(&mark);
            Ok(Some(Held {
                name: source.name.clone(),
                at,
                size: mark.size,
                sha256: mark.sha256,
            }))
        };
        let why = match one() {
            Ok(Some(held)) => {
                new.files.push(held);
                continue;
            }
            Ok(None) => None,
            // One picture that can't be read doesn't hold up the words.
            Err(Trouble::Here(why)) if source.own.is_none() => Some(why),
            Err(e) => return Err(e),
        };
        new.waiting.push(Waiting {
            name: source.name.clone(),
            why,
        });
    }

    let same = |old: &Manifest| {
        (&old.files, &old.waiting, &old.title, old.book, &old.device)
            == (&new.files, &new.waiting, &new.title, new.book, &new.device)
    };
    let newest = before.first().and_then(|(_, one)| one.as_ref());
    let mut untidy = None;
    if let Some(old) = newest.filter(|old| old.number == last && same(old)) {
        new.number = old.number;
    } else {
        new.number = last
            .checked_add(1)
            .ok_or_else(|| Trouble::Here("There is no room for another copy number.".into()))?;
        let here = |e: String| Trouble::Here(e);
        let text = serde_json::to_vec_pretty(&new).map_err(|e| here(e.to_string()))?;
        if text.len() as u64 > crate::manifest::MOST {
            return Err(Trouble::Here(
                "The list of files is too big to bring back.".into(),
            ));
        }
        let mark = Mark::of_bytes(&text);
        let dir = tempfile::tempdir().map_err(|e| here(e.to_string()))?;
        let from = copy_root(dir.path())?.join("copy.json");
        fs::write(&from, &text).map_err(|e| here(e.to_string()))?;
        let name = manifest_name(new.number, &mark);
        reserve(new.number)?;
        there.put(&from, &format!("{device}/{name}"), &mark)?;
        before.insert(0, (name, Some(new.clone())));
        // A laptop that tidied up just now didn't know that this copy needs
        // these files. From here on it does.
        let mut send_missing = || -> Result<()> {
            there.look_again()?;
            for held in &new.files {
                if there.files.contains_key(&held.at) {
                    continue;
                }
                let source = out.files.iter().find(|f| f.name == held.name);
                let source = source.ok_or_else(|| here("A file is missing.".into()))?;
                let ready = marks.ready(source, &pack_root)?;
                if (ready.mark.size, &ready.mark.sha256) != (held.size, &held.sha256) {
                    return Err(here("A file changed while it was sent.".into()));
                }
                there.put(&ready.path, &held.at, &ready.mark)?;
                uploaded += 1;
                bytes += held.size;
            }
            Ok(())
        };
        untidy = send_missing().err();
    }
    if untidy.is_none() {
        untidy = tidy(&mut there, device, &before).err();
    }
    Ok(Sent {
        number: new.number,
        uploaded,
        bytes,
        waiting: new.waiting,
        untidy,
    })
}

/// Delete what no copy needs any more. Keep the newest copy and the one before.
/// If something is missing in that one, keep the last complete one too.
fn tidy(there: &mut There, device: &str, mine: &[(String, Option<Manifest>)]) -> Result<()> {
    let good = mine
        .iter()
        .filter_map(|(name, one)| Some((name.as_str(), one.as_ref()?)));
    let mut keep: BTreeMap<&str, &Manifest> = good.clone().take(2).collect();
    // Words that were forgotten aren't kept for the sake of an older copy.
    let book = keep.values().map(|m| m.book).max();
    keep.retain(|_, m| Some(m.book) == book);
    // A list with missing files is no fallback either.
    let mut all_there = |m: &Manifest| -> Result<bool> {
        for file in &m.files {
            let mark = Mark {
                size: file.size,
                sha256: file.sha256.clone(),
            };
            if !there.has(&file.at, &mark)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    if keep.len() == 2
        && let Some((before, previous)) = good.clone().nth(1)
    {
        let there = all_there(previous)?;
        if !there || !previous.waiting.is_empty() {
            for (name, older) in good.clone().skip(2) {
                if Some(older.book) == book && older.waiting.is_empty() && all_there(older)? {
                    if !there {
                        keep.remove(before);
                    }
                    keep.insert(name, older);
                    break;
                }
            }
        }
    }
    remove_unused(there, device, mine, &keep)
}

/// Remove earlier generations even when no new upload is requested.
/// Keep every newer list. An unreadable one stops confirmation.
pub fn forget_before(shelf: &dyn Shelf, id: &str, device: &str, number: u64) -> Result<()> {
    let folder = Kind::Project.folder(id)?;
    plain(device)?;
    let mut files: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
    for entry in shelf.list_for_forget(&folder, device)? {
        files.entry(entry.name.clone()).or_default().push(entry);
    }
    let mut there = There {
        shelf,
        folder,
        files,
        verified: BTreeMap::new(),
    };
    let mut mine = Vec::new();
    for (_, name) in there.manifests().into_iter().filter(|m| m.0 == device) {
        let one = there.manifest(device, &name)?;
        mine.push((name, Some(one)));
    }
    let keep = mine
        .iter()
        .filter_map(|(name, one)| {
            let one = one.as_ref()?;
            (one.book >= number).then_some((name.as_str(), one))
        })
        .collect();
    remove_unused(&mut there, device, &mine, &keep)
}

fn remove_unused(
    there: &mut There,
    device: &str,
    mine: &[(String, Option<Manifest>)],
    keep: &BTreeMap<&str, &Manifest>,
) -> Result<()> {
    // A copy goes before its files, so none is left that has lost some.
    for (name, _) in mine.iter().filter(|m| !keep.contains_key(m.0.as_str())) {
        there.delete(&format!("{device}/{name}"))?;
    }
    let mut needed: BTreeSet<String> = BTreeSet::new();
    needed.extend(keep.values().flat_map(|m| &m.files).map(|f| f.at.clone()));
    let all: Vec<String> = there.files.keys().cloned().collect();
    for at in &all {
        let own = at.split_once('/').filter(|(dir, _)| *dir == device);
        if own.is_some_and(|(_, name)| is_own_name(name)) && !needed.contains(at) {
            there.delete(at)?;
        }
    }
    let unused = |at: &String, needed: &BTreeSet<String>| {
        let shared = at.split_once('/').filter(|(dir, _)| *dir == FILES);
        shared.is_some_and(|(_, name)| is_sum(name)) && !needed.contains(at)
    };
    let mut looked = false;
    loop {
        // One that can't be read may need any of the files they share.
        for (other, name) in there.manifests() {
            if other != device {
                let theirs = there.manifest(&other, &name)?;
                needed.extend(theirs.files.into_iter().map(|f| f.at));
            }
        }
        if looked || !all.iter().any(|at| unused(at, &needed)) {
            break;
        }
        // Sending can take long: another laptop's copy may be new since then.
        there.look_again()?;
        looked = true;
    }
    for at in &all {
        if unused(at, &needed) {
            there.delete(at)?;
        }
    }
    Ok(())
}
