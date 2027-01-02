//! A place for copies with every trouble a real one has. No test talks to
//! Drive.

use crate::shelf::{Entry, Mark, Result, Shelf, Trouble};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read as _;
use std::path::Path;

/// A request that goes wrong.
#[derive(Debug, Clone)]
pub enum Break {
    /// Nothing happened.
    Before(Trouble),
    /// It happened, and the answer got lost.
    After(Trouble),
}

#[derive(Default)]
pub struct StandIn {
    /// Drive takes two files with the same name.
    pub files: RefCell<BTreeMap<String, Vec<Vec<u8>>>>,
    pub calls: Cell<usize>,
    pub puts: Cell<usize>,
    pub breaks: RefCell<Option<(usize, Break)>>,
    /// The room left, in bytes.
    pub room: Cell<Option<usize>>,
    /// Does it know checksums?
    pub sums: Cell<bool>,
    /// Does a list miss what was put there since the one before?
    pub slow: Cell<bool>,
    late: RefCell<BTreeSet<String>>,
}

impl StandIn {
    pub fn names(&self) -> Vec<String> {
        self.files.borrow().keys().cloned().collect()
    }

    /// Let request number `n` from here on go wrong.
    pub fn break_at(&self, n: usize, how: Break) {
        *self.breaks.borrow_mut() = Some((self.calls.get() + n, how));
    }

    /// It works again. Did the request that was to go wrong come?
    pub fn mend(&self) -> bool {
        self.breaks.borrow_mut().take().is_none()
    }

    fn request<T>(&self, act: impl FnOnce() -> Result<T>) -> Result<T> {
        self.calls.set(self.calls.get() + 1);
        let now = self.breaks.borrow().as_ref().map(|b| b.0) == Some(self.calls.get());
        let how = now.then(|| self.breaks.borrow_mut().take()).flatten();
        match how {
            Some((_, Break::Before(e))) => Err(e),
            Some((_, Break::After(e))) => act().and(Err(e)),
            None => act(),
        }
    }

    fn give_back(&self, bytes: usize) {
        self.room
            .set(self.room.get().map(|n| n.saturating_add(bytes)));
    }
}

impl Shelf for StandIn {
    fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        self.request(|| {
            let late = std::mem::take(&mut *self.late.borrow_mut());
            let mut out = Vec::new();
            for (name, all) in &*self.files.borrow() {
                let Some(below) = name.strip_prefix(&format!("{folder}/")) else {
                    continue;
                };
                for bytes in all.iter().filter(|_| !late.contains(name)) {
                    let mark = Mark::of_bytes(bytes);
                    out.push(Entry {
                        name: below.to_string(),
                        size: mark.size,
                        sha256: self.sums.get().then_some(mark.sha256),
                    });
                }
            }
            Ok(out)
        })
    }

    fn put_over(&self, from: &Path, name: &str, mark: &Mark, others: usize) -> Result<()> {
        self.request(|| {
            let mut bytes = Vec::new();
            crate::shelf::open_source(from)
                .and_then(|mut file| Ok(file.read_to_end(&mut bytes)?))
                .map_err(|e| Trouble::Here(e.to_string()))?;
            if Mark::of_bytes(&bytes) != *mark {
                return Err(Trouble::Here("it changed while it was sent".into()));
            }
            if let Some(room) = self.room.get() {
                let left = room.checked_sub(bytes.len()).ok_or(Trouble::Full)?;
                self.room.set(Some(left));
            }
            self.puts.set(self.puts.get() + 1);
            let mut files = self.files.borrow_mut();
            let there = files.entry(name.to_string()).or_default();
            let keep = there.len().saturating_sub(others);
            self.give_back(there.drain(keep..).map(|bytes| bytes.len()).sum());
            if self.slow.get() {
                self.late.borrow_mut().insert(name.to_string());
            } else {
                if let Some(old) = there.pop() {
                    self.give_back(old.len());
                }
            }
            there.push(bytes);
            Ok(())
        })
    }

    fn get_matching(&self, name: &str, size: u64, to: &Path, sum: Option<&str>) -> Result<()> {
        self.request(|| {
            let files = self.files.borrow();
            // A name alone finds the first, whatever it is.
            let one = files.get(name).and_then(|all| {
                let same = |bytes: &&Vec<u8>, sum| {
                    bytes.len() as u64 == size && Mark::of_bytes(bytes).sha256.starts_with(sum)
                };
                match sum {
                    Some(sum) => all.iter().find(|bytes| same(bytes, sum)),
                    None => all.first(),
                }
            });
            let bytes = one.ok_or(Trouble::Damaged("it isn't there".into()))?;
            fs::write(to, bytes).map_err(|e| Trouble::Here(e.to_string()))
        })
    }

    fn delete(&self, name: &str) -> Result<()> {
        self.request(|| {
            let mut files = self.files.borrow_mut();
            if let Some(all) = files.get_mut(name) {
                if let Some(old) = all.pop() {
                    self.give_back(old.len());
                }
                if all.is_empty() {
                    files.remove(name);
                }
            }
            Ok(())
        })
    }
}
