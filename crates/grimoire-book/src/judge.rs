//! Two devices changed the same book: what may be merged without a word, and
//! what the writer has to choose.
//!
//! The other device's file is only ever tried on a throwaway copy. The book
//! itself never holds a merge that is still a question, and neither does what
//! this device uploads.
//!
//! What is judged is a *unit*: a text, by its ID, or a small file, by its
//! name. Texts that words moved between are judged and answered together.

use crate::doc::{Book, Kind, Scene, State, Text, style};
use crate::fresh_id;
use crate::ids::spans;
use anyhow::{Context, Result, anyhow, bail};
use grimoire_core::typst_text::to_working;
use grimoire_core::{merge, sources};
use loro::{ContainerTrait, ID, LoroDoc, VersionVector};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Whose version the writer takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Mine,
    Theirs,
    /// Both, one after the other where they differ.
    Both,
}

/// What another device's book means for this one.
pub enum Judged {
    /// Everything in it is here already, or it's from before a Forget.
    Old,
    /// It can be taken without asking.
    Fits(Trial),
    /// Some of it needs the writer.
    Asks(Trial),
}

/// The two versions, and the merge that was tried.
pub struct Trial {
    pub mine: State,
    pub theirs: State,
    /// The last version both had, if this device still knows it.
    pub base: Option<State>,
    /// What needs the writer.
    pub ask: BTreeSet<String>,
    bytes: Vec<u8>,
    merged: State,
    /// Texts to write anew: the same on both, but the merge doubled the change.
    settle: BTreeSet<String>,
    /// The other device forgot the history: its book takes the place of ours.
    newer: bool,
    /// The version of this book that was judged.
    when: VersionVector,
}

/// Is this unit a small file, and not a text?
pub fn is_file(unit: &str) -> bool {
    unit.contains(['/', '.'])
}

/// How the app was left standing, or a count it keeps, and not something
/// anybody wrote: the last one will do.
fn only_state(name: &str) -> bool {
    name.starts_with(".grimoire/writingdeck/ledger")
        || matches!(
            name,
            ".grimoire/progress.toml"
                | ".grimoire/days.txt"
                | ".grimoire/writingdeck/journal.json"
                | ".grimoire/writingdeck/layout.json"
                | ".grimoire/writingdeck/shell.json"
                | ".grimoire/writingdeck/shortcuts.json"
                | ".grimoire/writingdeck/tutorial.json"
                | ".grimoire/writingdeck/workspaces.json"
        )
}

fn same_words(a: Option<&Text>, b: Option<&Text>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.gone == b.gone && a.typst == b.typst && a.ids == b.ids,
        (None, None) => true,
        _ => false,
    }
}

/// One side changed it, or both the same way. `None`: they differ.
fn either<'a, T: PartialEq>(base: Option<&T>, mine: &'a T, theirs: &'a T) -> Option<&'a T> {
    if mine == theirs || base == Some(theirs) {
        Some(mine)
    } else if base == Some(mine) {
        Some(theirs)
    } else {
        None
    }
}

/// A text as its paragraphs and what stands between them: one more gap than
/// paragraphs.
fn parts(t: &Text) -> (Vec<String>, Vec<String>) {
    let chars: Vec<char> = t.typst.chars().collect();
    let (mut gaps, mut paras) = (Vec::new(), Vec::new());
    let mut from = 0;
    for (s, e) in spans(&chars) {
        gaps.push(chars[from..s].iter().collect());
        paras.push(chars[s..e].iter().collect());
        from = e;
    }
    gaps.push(chars[from..].iter().collect());
    (gaps, paras)
}

/// Can this paragraph reach past its own end? Everything the page can write
/// is whole in itself; source written by hand may not be.
fn reaches_out(paragraph: &str) -> bool {
    to_working(paragraph)
        .trim_start_matches('`')
        .starts_with("typst\n")
}

/// The merge that needs no question, when both changed one text: the same
/// paragraphs in the same order, and none changed on both.
fn predict(b: &Text, m: &Text, t: &Text) -> Option<String> {
    if m.held != b.held || t.held != b.held {
        return None; // One of them holds an answer already.
    }
    if m.ids != b.ids || t.ids != b.ids || b.ids.iter().any(String::is_empty) {
        return None;
    }
    if m.gone != b.gone || t.gone != b.gone {
        return None;
    }
    let ((bg, bp), (mg, mp), (tg, tp)) = (parts(b), parts(m), parts(t));
    let mut out = String::new();
    for (i, gap) in bg.iter().enumerate() {
        out.push_str(either(Some(gap), mg.get(i)?, tg.get(i)?)?);
        let Some(was) = bp.get(i) else { break };
        let (mine, theirs) = (mp.get(i)?, tp.get(i)?);
        if mine != was && theirs != was {
            return None; // Even the same change would come out doubled.
        }
        let new = if mine == was { theirs } else { mine };
        if new != was && (reaches_out(new) || reaches_out(was)) {
            return None;
        }
        out.push_str(new);
    }
    Some(out)
}

/// IDs of paragraphs and scenes that stand in more than one place.
fn twice(s: &State) -> BTreeMap<String, BTreeSet<String>> {
    let mut at: BTreeMap<String, Vec<&String>> = BTreeMap::new();
    for (id, t) in s.texts.iter().filter(|t| !t.1.gone) {
        for p in t.ids.iter().filter(|p| !p.is_empty()) {
            at.entry(format!("p {p}")).or_default().push(id);
        }
        for (scene, _) in t.scenes().1 {
            at.entry(format!("s {scene}")).or_default().push(id);
        }
    }
    at.into_iter()
        .filter(|(_, v)| v.len() > 1)
        .map(|(k, v)| (k, v.into_iter().cloned().collect()))
        .collect()
}

/// What the two have in common.
fn shared(a: &VersionVector, b: &VersionVector) -> VersionVector {
    let mut out = VersionVector::new();
    for (peer, n) in a.iter() {
        let n = (*n).min(b.get(peer).copied().unwrap_or(0));
        if n > 0 {
            out.insert(*peer, n);
        }
    }
    out
}

/// Is everything of `a` in `b`?
pub(crate) fn within(a: &VersionVector, b: &VersionVector) -> bool {
    a.iter().all(|(p, n)| b.get(p).copied().unwrap_or(0) >= *n)
}

/// The book as it was. A copy goes back in time, because a trimmed book can't
/// be copied at an earlier version.
fn at(doc: &LoroDoc, version: &VersionVector) -> Option<Book> {
    let old = doc.fork();
    style(&old);
    old.checkout(&doc.vv_to_frontiers(version)).ok()?;
    Some(Book::around(old))
}

/// The texts changed between two versions, going by the book's own record and
/// not by comparing: a change that was taken back is a change too.
fn touched(doc: &LoroDoc, from: &VersionVector, to: &VersionVector) -> Result<BTreeSet<String>> {
    let then = at(doc, to).context("the book can't go back that far")?;
    let owner = then.containers();
    let mut out = BTreeSet::new();
    for (peer, end) in to.iter() {
        let start = from.get(peer).copied().unwrap_or(0);
        if *end <= start {
            continue;
        }
        let len = usize::try_from(*end - start)?;
        for c in doc.get_changed_containers_in(ID::new(*peer, start), len) {
            out.extend(owner.get(&c.to_string()).cloned());
        }
    }
    Ok(out)
}

/// Every unit that hangs together with these.
fn with_links(seed: &BTreeSet<String>, links: &[(String, String)]) -> BTreeSet<String> {
    let mut set = seed.clone();
    loop {
        let n = set.len();
        for (a, b) in links {
            if set.contains(a) || set.contains(b) {
                set.insert(a.clone());
                set.insert(b.clone());
            }
        }
        if set.len() == n {
            return set;
        }
    }
}

/// A paragraph or a scene that is in different texts on the two sides ties
/// those texts together.
fn id_links(mine: &State, theirs: &State) -> Vec<(String, String)> {
    fn homes(s: &State) -> Vec<(String, &String)> {
        let mut out = Vec::new();
        for (id, t) in s.texts.iter().filter(|t| !t.1.gone) {
            let paras = t.ids.iter().filter(|p| !p.is_empty());
            out.extend(paras.map(|p| (format!("p {p}"), id)));
            let scenes = t.scenes().1.into_iter();
            out.extend(scenes.map(|(s, _)| (format!("s {s}"), id)));
        }
        out
    }
    let there: BTreeMap<String, &String> = homes(theirs).into_iter().collect();
    homes(mine)
        .into_iter()
        .filter_map(|(k, a)| {
            let b = there.get(&k)?;
            (*b != a).then(|| (a.clone(), (*b).clone()))
        })
        .collect()
}

// A split or join can leave a passage with no common paragraph ID.
// Check single words and short runs too, so a stray occurrence of a
// common word elsewhere need not hide the loss of a phrase.
fn passages(s: &str) -> impl Iterator<Item = &str> {
    s.lines()
        .filter(|line| crate::doc::scene_in(line).is_none())
        .flat_map(|line| {
            let mut starts = [0; 3];
            line.split(|c: char| c.is_whitespace() || c == '，')
                .filter(|w| !w.is_empty())
                .enumerate()
                .flat_map(move |(i, w)| {
                    let start = w.as_ptr() as usize - line.as_ptr() as usize;
                    starts.rotate_right(1);
                    starts[0] = start;
                    let ends = start + w.len();
                    starts
                        .into_iter()
                        .take((i + 1).min(3))
                        .map(move |a| &line[a..ends])
                })
        })
}

/// The text that a scene, or a page's own details, are in.
fn home_of(id: &str, s: &State) -> Option<String> {
    if s.texts.contains_key(id) {
        return Some(id.to_string());
    }
    s.texts
        .iter()
        .find(|(_, t)| !t.gone && t.scenes().1.iter().any(|(s, _)| *s == id))
        .map(|(k, _)| k.clone())
}

fn details(b: Option<&Scene>, m: &Scene, t: &Scene) -> Option<Scene> {
    Some(Scene {
        file: either(b.map(|b| &b.file), &m.file, &t.file)?.clone(),
        front: either(b.map(|b| &b.front), &m.front, &t.front)?.clone(),
        crlf: *either(b.map(|b| &b.crlf), &m.crlf, &t.crlf)?,
    })
}

/// A small file changed on both devices, where no line was changed on both.
fn small_file(name: &str, b: Option<&String>, m: &str, t: &str) -> Option<String> {
    if name == sources::FILENAME {
        // By their keys: two new ones often stand on the same line.
        let list = |s: &str| sources::Sources::parse(s).ok();
        let all = sources::Sources::merge(&list(b?)?, &list(m)?, &list(t)?);
        return all.ok()?.to_json().ok();
    }
    let pieces = merge::three_way(b?, m, t);
    (merge::clashes(&pieces) == 0)
        .then(|| merge::assemble(&pieces, &[]))
        .filter(|s| !name.ends_with(".toml") || grimoire_core::novel_toml::parses(s))
        // A list in JSON can merge by lines and still be no list.
        .filter(|s| {
            !(name.ends_with(".json") || m.starts_with('{'))
                || serde_json::from_str::<serde_json::Value>(s).is_ok()
        })
}

/// The sources of both, and mine where both changed the same one. One that was
/// taken out on one side and changed on the other stays.
fn both_sources(b: &str, m: &str, t: &str) -> Option<String> {
    let list = |s: &str| sources::Sources::parse(s).ok();
    let (b, mut m, mut t) = (list(b)?, list(m)?, list(t)?);
    let clash = sources::Sources::merge(&b, &m, &t).err();
    for key in clash.unwrap_or_default() {
        let one = m.get(&key).or(t.get(&key))?.clone();
        for side in [&mut m, &mut t] {
            side.remove(&key);
            side.add(one.clone()).ok()?;
        }
    }
    let all = sources::Sources::merge(&b, &m, &t).ok()?;
    all.to_json().ok()
}

impl Trial {
    /// What the merged book has to say where nobody needs to be asked:
    /// places, details and small files, one side's or both sides'.
    fn wanted(&mut self) -> State {
        let empty = State::default();
        let base = self.base.as_ref().unwrap_or(&empty);
        let mut want = State::default();
        let mut ask = Vec::new();
        for (id, r) in &self.merged.texts {
            let mut r = r.clone();
            if let (Some(m), Some(t)) = (self.mine.texts.get(id), self.theirs.texts.get(id)) {
                let b = base.texts.get(id).map(|b| &b.place);
                match either(b, &m.place, &t.place) {
                    Some(p) => r.place = p.clone(),
                    None => ask.push(id.clone()),
                }
            }
            want.texts.insert(id.clone(), r);
        }
        for (id, r) in &self.merged.scenes {
            let mut r = r.clone();
            if let (Some(m), Some(t)) = (self.mine.scenes.get(id), self.theirs.scenes.get(id)) {
                match details(base.scenes.get(id), m, t) {
                    Some(d) => r = d,
                    // One that is in no text any more bothers nobody.
                    None => {
                        ask.extend(home_of(id, &self.mine));
                        ask.extend(home_of(id, &self.theirs));
                    }
                }
            }
            want.scenes.insert(id.clone(), r);
        }
        let names = self.mine.files.keys().chain(self.theirs.files.keys());
        for name in names {
            let (b, m, t) = (
                base.files.get(name).cloned(),
                self.mine.files.get(name).cloned(),
                self.theirs.files.get(name).cloned(),
            );
            let one = if self.base.is_some() {
                either(Some(&b), &m, &t).cloned()
            } else if m.is_some() && t.is_some() {
                (m == t).then(|| m.clone())
            } else {
                Some(m.clone().or(t.clone()))
            };
            // Before its first source, a project has no list.
            let b = b.or_else(|| {
                let none = name == sources::FILENAME && self.base.is_some();
                none.then(|| "[]".to_string())
            });
            let new = match (one, &m, &t) {
                (Some(one), _, _) => one,
                (None, Some(m), Some(t)) if small_file(name, b.as_ref(), m, t).is_some() => {
                    small_file(name, b.as_ref(), m, t)
                }
                _ if only_state(name) => self.merged.files.get(name).cloned(),
                _ => {
                    ask.push(name.clone());
                    m.clone()
                }
            };
            if let Some(new) = new {
                want.files.insert(name.clone(), new);
            }
        }
        self.ask.extend(ask);
        want
    }

    // Outside the question the merge stands, whichever side is picked.
    // If either pick would lose shared words, include their homes and
    // check again: expanding one question may uncover another move.
    fn include_shared(&mut self, links: &[(String, String)]) {
        let live = |t: &&Text| !t.gone;
        let mut links = links.to_vec();
        if let Some(base) = &self.base {
            // A short passage can move while the other device deletes it.
            // Link only unambiguous moves, never all uses of a common word.
            fn homes(s: &State) -> std::collections::HashMap<&str, Option<&String>> {
                let mut home = std::collections::HashMap::new();
                for (id, t) in s.texts.iter().filter(|(_, t)| !t.gone) {
                    for w in passages(&t.typst) {
                        home.entry(w).and_modify(|v| *v = None).or_insert(Some(id));
                    }
                }
                home
            }
            let (m, t) = (homes(&self.mine), homes(&self.theirs));
            for (w, from) in homes(base) {
                let Some(from) = from else { continue };
                if let (Some(Some(to)), None) | (None, Some(Some(to))) = (m.get(w), t.get(w))
                    && *to != from
                {
                    links.push((from.clone(), (*to).clone()));
                }
            }
            self.ask = with_links(&self.ask, &links);
        }
        let mine: HashSet<_> = self
            .mine
            .texts
            .values()
            .filter(live)
            .flat_map(|t| passages(&t.typst))
            .collect();
        let shared: HashSet<_> = self
            .theirs
            .texts
            .values()
            .filter(live)
            .flat_map(|t| passages(&t.typst))
            .filter(|w| mine.contains(w))
            .collect();
        loop {
            let mut missing = shared.clone();
            for (id, t) in &self.merged.texts {
                if self.ask.contains(id) {
                    continue;
                }
                let t = if self.settle.contains(id) {
                    &self.mine.texts[id]
                } else {
                    t
                };
                if !t.gone {
                    for w in passages(&t.typst) {
                        missing.remove(w);
                    }
                }
            }
            let mut more = BTreeSet::new();
            for side in [&self.mine, &self.theirs] {
                let mut lost = missing.clone();
                for id in &self.ask {
                    if let Some(t) = side.texts.get(id).filter(live) {
                        for w in passages(&t.typst) {
                            lost.remove(w);
                        }
                    }
                }
                if !lost.is_empty() {
                    for (id, t) in &side.texts {
                        if !t.gone && passages(&t.typst).any(|w| lost.contains(w)) {
                            more.insert(id.clone());
                        }
                    }
                }
            }
            if more.is_empty() {
                break;
            }
            self.ask.extend(with_links(&more, &links));
        }
    }

    /// The version a pick stands for, for the units that ask.
    pub fn version(&self, pick: Pick) -> State {
        let side = match pick {
            Pick::Theirs => &self.theirs,
            _ => &self.mine,
        };
        let mut out = State::default();
        for unit in &self.ask {
            if is_file(unit) {
                let mut file = side.files.get(unit).cloned();
                if pick == Pick::Both {
                    let theirs = self.theirs.files.get(unit);
                    let base = self.base.as_ref().and_then(|b| b.files.get(unit));
                    let base = base.map_or("[]", |b| b.as_str());
                    if let (sources::FILENAME, Some(m), Some(t)) = (unit.as_str(), &file, theirs) {
                        file = both_sources(base, m, t).or(file);
                    }
                    file = file.or_else(|| theirs.cloned());
                }
                out.files.extend(file.map(|f| (unit.clone(), f)));
                continue;
            }
            let text = match pick {
                Pick::Both => self.both(unit),
                _ => side.texts.get(unit).cloned(),
            };
            out.texts.extend(text.map(|t| (unit.clone(), t)));
        }
        if pick == Pick::Both {
            self.keep_shared(&mut out);
            self.tidy_both(&mut out);
        }
        let mut wanted: Vec<String> = Vec::new();
        for (id, t) in &out.texts {
            wanted.push(id.clone());
            wanted.extend(t.scenes().1.iter().map(|(s, _)| s.to_string()));
        }
        for id in wanted {
            let other = self.theirs.scenes.get(&id).or(self.mine.scenes.get(&id));
            if let Some(d) = side.scenes.get(&id).or(other) {
                out.scenes.insert(id, d.clone());
            }
        }
        out
    }

    /// One text with what both wrote: mine, with their paragraphs where they
    /// stand in theirs.
    fn both(&self, unit: &str) -> Option<Text> {
        let (m, t) = (self.mine.texts.get(unit), self.theirs.texts.get(unit));
        let (m, t) = match (m, t) {
            (Some(m), Some(t)) if m.gone == t.gone => (m, t),
            // Deleted on one of them: the other one's words are the draft.
            (Some(m), _) if !m.gone => return Some(m.clone()),
            (_, Some(t)) => return Some(t.clone()),
            (m, None) => return m.cloned(),
        };
        let base = self.base.as_ref().and_then(|b| b.texts.get(unit));
        type List = Vec<(String, String)>;
        let list = |t: &Text| -> List { t.ids.iter().cloned().zip(parts(t).1).collect() };
        let (b, mine, theirs) = (base.map(list).unwrap_or_default(), list(m), list(t));
        let find = |l: &List, id: &str| -> Option<String> {
            let one = l.iter().find(|(i, _)| i == id && !id.is_empty());
            one.map(|(_, words)| words.clone())
        };
        let mut out: List = Vec::new();
        for (id, words) in &mine {
            match (find(&b, id), find(&theirs, id)) {
                // They took it out, and I didn't touch it.
                (Some(was), None) if was == *words => {}
                (Some(was), Some(new)) if was == *words => out.push((id.clone(), new)),
                (was, Some(new)) if new != *words && was.as_ref() != Some(&new) => {
                    out.push((id.clone(), words.clone()));
                    out.push((fresh_id(), new));
                }
                _ => out.push((id.clone(), words.clone())),
            }
        }
        let mut after = 0;
        for (id, words) in &theirs {
            if let Some(i) = out.iter().position(|(i, _)| i == id && !id.is_empty()) {
                // Behind both versions of it.
                let mut i = i + 1;
                while i < out.len() && find(&mine, &out[i].0).is_none() && !b.is_empty() {
                    i += 1;
                }
                after = i;
                continue;
            }
            let mine_took_it_out = find(&b, id).as_ref() == Some(words);
            let already = out.iter().any(|(_, w)| w == words) && id.is_empty();
            if !mine_took_it_out && !already {
                out.insert(after, (id.clone(), words.clone()));
                after += 1;
            }
        }
        let mut text = m.clone();
        text.typst = out.iter().map(|(_, w)| format!("\n\n{w}")).collect();
        text.ids = out.into_iter().map(|(id, _)| id).collect();
        Some(text)
    }

    // The common version can have the same passage in two chapters.
    // Each chapter then sees a deletion. Put missing shared paragraphs
    // back in their order on this laptop.
    fn keep_shared(&self, draft: &mut State) {
        let ids = |s: &State| -> HashSet<String> {
            s.texts
                .iter()
                .filter(|(id, t)| self.ask.contains(*id) && !t.gone)
                .flat_map(|(_, t)| t.ids.iter().filter(|p| !p.is_empty()).cloned())
                .collect()
        };
        let mut lost: HashSet<_> = self
            .theirs
            .texts
            .iter()
            .filter(|(id, t)| self.ask.contains(*id) && !t.gone)
            .flat_map(|(_, t)| passages(&t.typst))
            .collect();
        for t in draft.texts.values().filter(|t| !t.gone) {
            for w in passages(&t.typst) {
                lost.remove(w);
            }
        }
        let mut missing = ids(&self.theirs);
        for id in ids(draft) {
            missing.remove(&id);
        }
        for (unit, t) in draft.texts.iter_mut().filter(|(_, t)| !t.gone) {
            let Some(m) = self.mine.texts.get(unit).filter(|m| !m.gone) else {
                continue;
            };
            if lost.is_empty() && !m.ids.iter().any(|id| missing.contains(id)) {
                continue;
            }
            let mut words = parts(t).1;
            let mut at = 0;
            for (id, p) in m.ids.iter().zip(parts(m).1) {
                if missing.remove(id) || passages(&p).any(|w| lost.contains(w)) {
                    for w in passages(&p) {
                        lost.remove(w);
                    }
                    words.insert(at, p);
                    t.ids.insert(at, id.clone());
                    at += 1;
                } else if !id.is_empty()
                    && let Some(i) = t.ids.iter().position(|k| k == id)
                {
                    at = i + 1;
                }
            }
            t.typst = words.iter().map(|w| format!("\n\n{w}")).collect();
        }
    }

    /// Words that moved on one device and changed on the other are in two
    /// texts of the draft now. One of them is enough where they say the same.
    fn tidy_both(&self, draft: &mut State) {
        let mut seen: BTreeMap<String, String> = BTreeMap::new();
        let elsewhere = |s: &State| -> HashSet<String> {
            let rest = s
                .texts
                .iter()
                .filter(|(k, t)| !t.gone && !self.ask.contains(*k));
            rest.flat_map(|(_, t)| t.ids.clone()).collect()
        };
        let taken = elsewhere(&self.mine);
        let mut scenes = HashSet::new();
        for t in draft.texts.values_mut().filter(|t| !t.gone) {
            let words = parts(t).1;
            let mut kept = Vec::new();
            for (id, words) in t.ids.iter().zip(words) {
                if t.kind == Kind::Chapter
                    && let Some(scene) = crate::doc::scene_in(&words)
                    && !scenes.insert(scene.to_string())
                {
                    continue;
                }
                match seen.get(id) {
                    Some(same) if *same == words => {}
                    Some(_) => kept.push((fresh_id(), words)),
                    None if taken.contains(id) => kept.push((fresh_id(), words)),
                    None => {
                        if !id.is_empty() {
                            seen.insert(id.clone(), words.clone());
                        }
                        kept.push((id.clone(), words));
                    }
                }
            }
            if kept.len() != t.ids.len() || kept.iter().zip(&t.ids).any(|(k, id)| k.0 != *id) {
                t.typst = kept.iter().map(|(_, w)| format!("\n\n{w}")).collect();
                t.ids = kept.into_iter().map(|(id, _)| id).collect();
            }
        }
    }

    /// Do both show what this one shows? If not, the screen is out of date.
    fn shows(&self, other: &Trial) -> bool {
        self.mine == other.mine && self.theirs == other.theirs && self.ask == other.ask
    }
}

impl Book {
    /// Which text each part of the book belongs to.
    fn containers(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (id, t) in self.state().texts {
            if let Some(m) = self.entry("texts", &id) {
                out.insert(m.id().to_string(), id.clone());
            }
            out.insert(t.held, id);
        }
        out
    }

    /// What this other device's file means for the book. Changes nothing.
    pub fn judge(&self, bytes: &[u8]) -> Result<Judged> {
        let other = Book::read(bytes)?;
        if other.project() != self.project() {
            bail!("this file belongs to another project");
        }
        let (here, there) = (self.number(), other.number());
        if there < here {
            return Ok(Judged::Old);
        }
        let (my_version, their_version) = (self.version(), other.version());
        if there == here && within(&their_version, &my_version) {
            return Ok(Judged::Old);
        }
        let mut trial = if there > here {
            self.judge_newer(&other, bytes)?
        } else {
            self.judge_merge(&other, bytes)?
        };
        let mut links = self.moves_beside(&other)?;
        links.extend(id_links(&trial.mine, &trial.theirs));
        trial.ask = with_links(&trial.ask, &links);
        trial.include_shared(&links);
        Ok(if trial.ask.is_empty() {
            Judged::Fits(trial)
        } else {
            Judged::Asks(trial)
        })
    }

    /// The moves that one of the two books knows and the other doesn't.
    fn moves_beside(&self, other: &Book) -> Result<Vec<(String, String)>> {
        let (a, b) = (self.carried(), other.carried());
        let all = a.iter().chain(&b);
        Ok(all
            .filter(|(k, _)| !(a.contains_key(*k) && b.contains_key(*k)))
            .map(|(_, v)| v.clone())
            .collect())
    }

    fn judge_merge(&self, other: &Book, bytes: &[u8]) -> Result<Trial> {
        let trial = Book::around(self.doc.fork());
        style(&trial.doc);
        let mine = self.state();
        let theirs = other.state();
        let mut out = Trial {
            mine,
            theirs,
            base: None,
            ask: BTreeSet::new(),
            bytes: bytes.to_vec(),
            merged: State::default(),
            settle: BTreeSet::new(),
            newer: false,
            when: self.version(),
        };
        if !trial.add(bytes)? {
            // Its past was trimmed further than ours reaches. It can't be
            // taken in, only looked at.
            bail!("this device was away too long to merge the two versions");
        }
        let (my_version, their_version) = (self.version(), other.version());
        out.merged = trial.state();
        out.base = at(&trial.doc, &shared(&my_version, &their_version)).map(|b| b.state());
        let new_mine = touched(&trial.doc, &their_version, &my_version)?;
        let new_theirs = touched(&trial.doc, &my_version, &their_version)?;
        let mut links = self.moves_beside(other)?;
        links.extend(id_links(&out.mine, &out.theirs));
        out.judge_texts(&new_mine, &new_theirs, &links);
        for (id, places) in twice(&out.merged) {
            if !twice(&out.mine).contains_key(&id) && !twice(&out.theirs).contains_key(&id) {
                out.ask.extend(places);
            }
        }
        out.wanted();
        Ok(out)
    }

    /// The other device forgot the history, so there is nothing to merge with:
    /// its book is taken, and what was written here since is asked about.
    fn judge_newer(&self, other: &Book, bytes: &[u8]) -> Result<Trial> {
        let (mine, theirs) = (self.state(), other.state());
        let known = other.covers(self.number());
        let changed = match &known {
            Some(v) => touched(&self.doc, v, &self.version())?,
            None => mine.texts.keys().cloned().collect(),
        };
        let base = known
            .as_ref()
            .and_then(|v| at(&self.doc, &shared(v, &self.version())))
            .map(|b| b.state());
        let mut links = self.moves_beside(other)?;
        links.extend(id_links(&mine, &theirs));
        let mut ask = BTreeSet::new();
        for unit in &changed {
            let group = with_links(&[unit.clone()].into(), &links);
            let same = |g: &String| {
                let (a, b) = (mine.texts.get(g), theirs.texts.get(g));
                same_words(a, b) || a.is_none_or(|a| a.gone) && b.is_none_or(|b| b.gone)
            };
            if !group.iter().all(same) {
                ask.extend(group);
            }
        }
        let mut out = Trial {
            merged: theirs.clone(),
            mine,
            theirs,
            base,
            ask,
            bytes: bytes.to_vec(),
            settle: BTreeSet::new(),
            newer: true,
            when: self.version(),
        };
        out.wanted();
        Ok(out)
    }

    /// Take a file that fits. If the book changed since it was judged, it's
    /// judged again: the writer may have to be asked now.
    pub fn accept(&mut self, mut trial: Trial) -> Result<()> {
        if trial.when != self.version() {
            trial = match self.judge(&trial.bytes)? {
                Judged::Old => return Ok(()),
                Judged::Fits(now) | Judged::Asks(now) => now,
            };
        }
        if !trial.ask.is_empty() {
            bail!("this needs an answer first");
        }
        self.take(trial, &State::default())
    }

    /// Write the writer's answer. `false`: something changed since `shown` was
    /// put on the screen, and it has to be shown again.
    pub fn answer_with(&mut self, shown: &Trial, pick: Pick) -> Result<bool> {
        let Judged::Asks(now) = self.judge(&shown.bytes)? else {
            return Ok(false);
        };
        if !now.shows(shown) {
            return Ok(false);
        }
        let mut answer = shown.version(pick);
        for unit in &shown.ask {
            if !is_file(unit) && !answer.texts.contains_key(unit) {
                // It isn't there on the side that was taken.
                let other = shown.mine.texts.get(unit).or(shown.theirs.texts.get(unit));
                let other = other.context("a text is on neither side")?;
                answer.texts.insert(
                    unit.clone(),
                    Text {
                        gone: true,
                        typst: String::new(),
                        ids: Vec::new(),
                        ..other.clone()
                    },
                );
            }
        }
        self.take(now, &answer)?;
        Ok(true)
    }

    fn take(&mut self, mut trial: Trial, answer: &State) -> Result<()> {
        let want = trial.wanted();
        let new = if trial.newer {
            Book::read(&trial.bytes)?
        } else {
            let copy = Book::around(self.doc.fork());
            style(&copy.doc);
            if !copy.add(&trial.bytes)? {
                bail!("a part of the other version is missing");
            }
            copy
        };
        let asked = |id: &String| trial.ask.contains(id);
        for (id, t) in want.texts.iter().filter(|(id, _)| !asked(id)) {
            if trial.settle.contains(id) {
                let m = trial.mine.texts.get(id).context("a text is missing")?;
                new.answer(id, m)?;
            }
            let gone = trial.merged.texts.get(id).is_some_and(|r| r.gone);
            new.place(id, t.kind, &t.place, gone)?;
        }
        for (id, d) in &want.scenes {
            new.describe(id, answer.scenes.get(id).unwrap_or(d))?;
        }
        let names = new.state().files;
        for name in names
            .keys()
            .chain(want.files.keys())
            .chain(answer.files.keys())
        {
            let text = if asked(name) {
                answer.files.get(name)
            } else {
                want.files.get(name)
            };
            new.file(name, text.map(String::as_str))?;
        }
        for (id, t) in &answer.texts {
            new.answer(id, t)?;
        }
        for (id, d) in &answer.scenes {
            new.describe(id, d)?;
        }
        // An answer may carry words between the texts it covers.
        let mut texts = answer.texts.keys();
        if let Some(first) = texts.next() {
            for other in texts {
                new.carry(first, other)?;
            }
        }
        new.no_name_twice()?;
        new.doc.commit();
        *self = new;
        self.merged = true;
        Ok(())
    }

    /// Two devices can each make a `03-New.md`. The later ID steps aside, on
    /// every device the same one.
    fn no_name_twice(&self) -> Result<()> {
        let s = self.state();
        let mut used: HashSet<String> = HashSet::new();
        let mut free = |place: &str| -> String {
            let (stem, end) = match place.strip_suffix(".md") {
                Some(stem) => (stem, ".md"),
                None => (place, ""),
            };
            let mut n = 1;
            let mut name = place.to_string();
            while !used.insert(name.to_lowercase()) {
                n += 1;
                name = format!("{stem}-{n}{end}");
            }
            name
        };
        for (id, t) in s.texts.iter().filter(|(_, t)| !t.gone) {
            let place = free(&t.place);
            if place != t.place {
                self.place(id, t.kind, &place, false)?;
            }
            if t.kind == Kind::Page {
                let file = place.rsplit('/').next().unwrap_or(&place).to_string();
                if let Some(d) = s.scenes.get(id).filter(|d| d.file != file) {
                    self.describe(id, &Scene { file, ..d.clone() })?;
                }
                continue;
            }
            let (stray, marked) = t.scenes();
            if !stray.is_empty() {
                // Give these words their own marker before another merge
                // can leave a second piece with the chapter's fallback name.
                let scene = fresh_id();
                let mut fixed = t.clone();
                fixed.place.clone_from(&place);
                fixed.typst = format!(
                    "\n\n#scene(\"{scene}\")\n\n{}",
                    t.typst.trim_start_matches('\n')
                );
                fixed.ids.insert(0, fresh_id());
                self.answer(id, &fixed)?;
                self.describe(&scene, &crate::working::details(&s, &scene))?;
                free(&format!("{place}/99-Found-{scene}.md"));
            }
            let mut scenes: Vec<&str> = marked.into_iter().map(|(s, _)| s).collect();
            scenes.sort_unstable();
            for scene in scenes {
                let d = crate::working::details(&s, scene);
                let name = free(&format!("{place}/{}", d.file));
                let file = name[place.len() + 1..].to_string();
                if file != d.file {
                    self.describe(scene, &Scene { file, ..d })?;
                }
            }
        }
        Ok(())
    }
}

impl Trial {
    fn judge_texts(
        &mut self,
        new_mine: &BTreeSet<String>,
        new_theirs: &BTreeSet<String>,
        links: &[(String, String)],
    ) {
        let all: BTreeSet<String> = self
            .mine
            .texts
            .keys()
            .chain(self.theirs.texts.keys())
            .cloned()
            .collect();
        let mut done: BTreeSet<String> = BTreeSet::new();
        for unit in &all {
            if done.contains(unit) {
                continue;
            }
            let mut group = with_links(&[unit.clone()].into(), links);
            group.retain(|g| all.contains(g));
            done.extend(group.iter().cloned());
            let mine_new = group.iter().any(|g| new_mine.contains(g));
            let theirs_new = group.iter().any(|g| new_theirs.contains(g));
            let (m, t, r) = (&self.mine.texts, &self.theirs.texts, &self.merged.texts);
            if !(mine_new && theirs_new) {
                // One of them has nothing new here: the merge is the other's.
                let from = if theirs_new { t } else { m };
                if !group.iter().all(|g| same_words(from.get(g), r.get(g))) {
                    self.ask.extend(group);
                }
                continue;
            }
            if group.iter().all(|g| same_words(m.get(g), t.get(g))) {
                let other = group
                    .iter()
                    .filter(|g| !same_words(m.get(*g), r.get(*g)))
                    .cloned();
                self.settle.extend(other);
                continue;
            }
            let base = self.base.as_ref().map(|b| &b.texts);
            let quiet = group.len() == 1 && {
                let texts = (
                    base.and_then(|b| b.get(unit)),
                    m.get(unit),
                    t.get(unit),
                    r.get(unit),
                );
                match texts {
                    (Some(b), Some(m), Some(t), Some(r)) => {
                        r.ids == b.ids
                            && r.gone == b.gone
                            && predict(b, m, t).is_some_and(|w| w == r.typst)
                    }
                    _ => false,
                }
            };
            if !quiet {
                self.ask.extend(group);
            }
        }
    }
}

impl Book {
    /// Which project this is. Two books that aren't the same project never
    /// merge.
    pub fn project(&self) -> String {
        self.about("project").unwrap_or_default()
    }

    /// How often its history was forgotten, and by which device last.
    pub fn number(&self) -> (u64, String) {
        let said = self.about("number").unwrap_or_default();
        let (n, who) = said.split_once(' ').unwrap_or(("0", ""));
        (n.parse().unwrap_or(0), who.to_string())
    }

    /// How much of book `number` the device had that forgot it.
    fn covers(&self, number: (u64, String)) -> Option<VersionVector> {
        let said = self.about("covers")?;
        let (of, rest) = said.split_once('|')?;
        if of != format!("{} {}", number.0, number.1) {
            return None;
        }
        let mut out = VersionVector::new();
        for one in rest.split_whitespace() {
            let (peer, n) = one.split_once(':')?;
            out.insert(peer.parse().ok()?, n.parse().ok()?);
        }
        Some(out)
    }

    /// The same book with nothing of its past in it.
    pub fn without_past(&self) -> Result<Book> {
        let new = Book::new();
        let (n, who) = self.number();
        new.tell("project", &self.project())?;
        new.tell("number", &format!("{} {}", n + 1, fresh_id()))?;
        let version: Vec<String> = self
            .version()
            .iter()
            .map(|(peer, n)| format!("{peer}:{n}"))
            .collect();
        new.tell("covers", &format!("{n} {who}|{}", version.join(" ")))?;
        let s = self.state();
        let mut scenes: HashSet<&str> = HashSet::new();
        for (id, t) in &s.texts {
            if t.gone {
                // That it was deleted is known. What it said isn't.
                new.answer(
                    id,
                    &Text {
                        typst: String::new(),
                        ids: Vec::new(),
                        ..t.clone()
                    },
                )?;
                continue;
            }
            new.answer(id, t)?;
            scenes.insert(id);
            scenes.extend(t.scenes().1.iter().map(|(s, _)| *s));
        }
        for (id, d) in s.scenes.iter().filter(|(id, _)| scenes.contains(&***id)) {
            new.describe(id, d)?;
        }
        for (name, text) in &s.files {
            new.file(name, Some(text))?;
        }
        for (from, to) in self.carried().values() {
            new.carry(from, to)?;
        }
        new.doc.commit();
        Ok(new)
    }

    /// The same book, remembering only what came after `kept`. Every device
    /// must have all of `kept`.
    pub fn trimmed(&self, kept: &VersionVector) -> Result<Book> {
        if !within(kept, &self.version()) {
            bail!("another device has changes that aren't here yet");
        }
        let from = self.doc.vv_to_frontiers(kept);
        let bytes = self
            .doc
            .export(loro::ExportMode::shallow_snapshot(&from))
            .map_err(|e| anyhow!("the history can't be shortened ({e})"))?;
        Book::read(&bytes)
    }
}

#[cfg(test)]
#[path = "judge_sim.rs"]
mod sim;
#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
