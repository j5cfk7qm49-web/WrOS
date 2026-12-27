//! Real editor-operation ledger and injected monotonic/civil clocks.
//! Source text is never serialized. Inter-edit activity is explicitly bounded;
//! neither a wall-clock baseline nor Git can become gross/typing-time evidence.
use crate::{
    measure::{Counts, Mutation, Origin},
    statefile::{self, Store, Validate},
};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, FixedOffset, Local, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    pub mono_ms: u64,
    pub wall: DateTime<FixedOffset>,
    pub zone: Option<String>,
}
impl Moment {
    pub fn day(&self) -> String {
        self.wall.format("%Y-%m-%d").to_string()
    }
    pub fn stamp(&self) -> String {
        self.wall.to_rfc3339()
    }
    pub fn validate(&self) -> Result<()> {
        crate::journal::date(&self.day())?;
        if let Some(z) = &self.zone {
            let zone: Tz = z.parse().context("unknown IANA timezone")?;
            if self.wall.with_timezone(&zone).offset().fix() != *self.wall.offset() {
                bail!("timezone/offset mismatch");
            }
        }
        Ok(())
    }
}
use chrono::Offset;
pub trait Clock: Send {
    fn now(&self) -> Moment;
}
pub struct SystemClock {
    base: Instant,
}
impl Default for SystemClock {
    fn default() -> Self {
        Self {
            base: Instant::now(),
        }
    }
}
fn system_zone() -> Option<Tz> {
    std::env::var("TZ")
        .ok()
        .and_then(|s| s.trim_start_matches(':').parse().ok())
        .or_else(|| {
            fs::read_link("/etc/localtime").ok().and_then(|p| {
                p.to_string_lossy()
                    .split("zoneinfo/")
                    .nth(1)
                    .and_then(|s| s.parse().ok())
            })
        })
        .or_else(|| {
            fs::read_to_string("/etc/timezone")
                .ok()
                .and_then(|s| s.trim().parse().ok())
        })
}
impl Clock for SystemClock {
    fn now(&self) -> Moment {
        let wall = Local::now().fixed_offset();
        let zone = system_zone()
            .filter(|z| wall.with_timezone(z).offset().fix() == *wall.offset())
            .map(|z| z.name().into());
        Moment {
            mono_ms: self.base.elapsed().as_millis().min(u64::MAX as u128) as u64,
            wall,
            zone,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Role {
    Manuscript,
    Notes,
    Research,
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    Drafting,
    Revision,
    ReadThrough,
}
impl Mode {
    pub fn next(self) -> Self {
        match self {
            Self::Drafting => Self::Revision,
            Self::Revision => Self::ReadThrough,
            Self::ReadThrough => Self::Drafting,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    pub role: Role,
}
impl Validate for Source {
    fn validate(&self) -> Result<()> {
        crate::pins::source_relative(&self.path)?;
        if self.role == Role::Manuscript && !self.path.starts_with("manuscript") {
            bail!("manuscript ledger source outside manuscript");
        }
        if self.role == Role::Research && !self.path.starts_with("research") {
            bail!("research ledger source outside research");
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Activity {
    pub date: Option<String>,
    pub zone: Option<String>,
    pub span_start: String,
    pub span_end: String,
    pub milliseconds: u64,
    pub typed_pair: bool,
}
#[derive(Default)]
pub struct ActiveClock {
    last: Option<(Moment, Source, Mode, Origin)>,
}
impl ActiveClock {
    pub fn pause(&mut self) {
        self.last = None;
    }
    /// Credit only an observed pair of edits, never startup, idle tail, a long
    /// gap, another document/mode, or restored/imported text. UTC/zone changes
    /// retain monotonic duration as unassigned, not invented daily time.
    pub fn edit(
        &mut self,
        now: Moment,
        source: &Source,
        mode: Mode,
        origin: Origin,
        idle_ms: u64,
    ) -> Vec<Activity> {
        let previous = self
            .last
            .replace((now.clone(), source.clone(), mode, origin));
        let Some((old, old_source, old_mode, old_origin)) = previous else {
            return vec![];
        };
        let Some(elapsed) = now.mono_ms.checked_sub(old.mono_ms) else {
            return vec![];
        };
        if elapsed == 0
            || elapsed > idle_ms
            || old_source != *source
            || old_mode != mode
            || matches!(origin, Origin::Restore | Origin::Programmatic)
            || matches!(old_origin, Origin::Restore | Origin::Programmatic)
        {
            return vec![];
        }
        let typed = origin == Origin::Typing && old_origin == Origin::Typing;
        let activity = |date: Option<String>, ms| Activity {
            span_start: date.clone().unwrap_or_else(|| old.day().min(now.day())),
            span_end: date.clone().unwrap_or_else(|| old.day().max(now.day())),
            date,
            zone: now.zone.clone(),
            milliseconds: ms,
            typed_pair: typed,
        };
        let utc_ms = now.wall.timestamp_millis() - old.wall.timestamp_millis();
        if old.validate().is_err()
            || now.validate().is_err()
            || old.zone != now.zone
            || utc_ms <= 0
            || (utc_ms as i128 - elapsed as i128).abs() > 20
        {
            return vec![activity(None, elapsed)];
        }
        if old.day() == now.day() && old.wall.offset() == now.wall.offset() {
            return vec![activity(Some(now.day()), elapsed)];
        }
        let Some(zone) = now.zone.as_ref().and_then(|z| z.parse::<Tz>().ok()) else {
            return vec![activity(None, elapsed)];
        };
        let first = old.wall.with_timezone(&zone).date_naive();
        let last = now.wall.with_timezone(&zone).date_naive();
        if first == last {
            return vec![activity(Some(first.to_string()), elapsed)];
        }
        // Binary search the actual IANA civil-date boundary, including DST. No
        // assumption that a day lasts 24 hours or offset remains fixed overnight.
        let mut low = 0i64;
        let mut high = utc_ms;
        while low < high {
            let mid = low + (high - low) / 2;
            let Some(at) = Utc
                .timestamp_millis_opt(old.wall.timestamp_millis() + mid)
                .single()
            else {
                return vec![activity(None, elapsed)];
            };
            let date = at.with_timezone(&zone).date_naive();
            if date == first {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let split = ((low as u128 * elapsed as u128) / utc_ms as u128) as u64;
        vec![
            activity(Some(first.to_string()), split),
            activity(Some(last.to_string()), elapsed - split),
        ]
        .into_iter()
        .filter(|a| a.milliseconds > 0)
        .collect()
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub date: String,
    pub zone: Option<String>,
    pub first_at: String,
    pub last_at: String,
    pub source: Source,
    pub mode: Mode,
    pub origin: Origin,
    pub counts: Counts,
    pub activity: Vec<Activity>,
}
impl Validate for Entry {
    fn validate(&self) -> Result<()> {
        crate::journal::date(&self.date)?;
        self.source.validate()?;
        if !identifier(&self.id) || self.activity.len() > 16 {
            bail!("invalid ledger identity/activity bound");
        }
        let first = DateTime::parse_from_rfc3339(&self.first_at)?;
        let last = DateTime::parse_from_rfc3339(&self.last_at)?;
        if last.format("%Y-%m-%d").to_string() != self.date
            || first.format("%Y-%m-%d").to_string() != self.date
        {
            bail!("ledger date differs from observed local date");
        }
        if let Some(z) = &self.zone {
            let _: Tz = z.parse().context("unknown IANA timezone")?;
        }
        for a in &self.activity {
            crate::journal::date(&a.span_start)?;
            crate::journal::date(&a.span_end)?;
            if a.span_start > a.span_end
                || a.date
                    .as_ref()
                    .is_some_and(|d| d != &a.span_start || d != &a.span_end)
            {
                bail!("invalid activity civil span");
            }
            if let Some(d) = &a.date {
                crate::journal::date(d)?;
            }
            if let Some(z) = &a.zone {
                let _: Tz = z.parse().context("unknown activity IANA timezone")?;
            }
            if a.milliseconds > 31_622_400_000 {
                bail!("activity exceeds yearly bound");
            }
        }
        if [
            self.counts.added,
            self.counts.removed,
            self.counts.foot_added,
            self.counts.foot_removed,
            self.counts.to_footnote,
            self.counts.from_footnote,
            self.counts.to_excluded,
            self.counts.from_excluded,
            self.counts.foot_to_excluded,
            self.counts.excluded_to_foot,
            self.counts.gaps,
        ]
        .into_iter()
        .any(|n| n > 1_000_000_000_000)
            || self.counts.operations > 1_000_000_000
            || self.counts.inserted_chars > 1_000_000_000_000
            || self.counts.deleted_chars > 1_000_000_000_000
        {
            bail!("ledger counters out of range");
        }
        Ok(())
    }
}
fn identifier(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    version: u32,
    session: String,
    part: u32,
    entries: Vec<Entry>,
}
impl Validate for Part {
    fn validate(&self) -> Result<()> {
        if self.version != 1
            || !identifier(&self.session)
            || self.part == 0
            || self.entries.len() > 128
        {
            bail!("unknown/invalid ledger part; preserved");
        }
        let mut ids = BTreeSet::new();
        for e in &self.entries {
            e.validate()?;
            if !ids.insert(&e.id) || !e.id.starts_with(&format!("{}-", self.session)) {
                bail!("conflicting ledger record ID");
            }
        }
        Ok(())
    }
}

pub const FOLD_FILES: usize = 1024;
/// Operation IDs of parts outside a fold, read once per maintenance pass. The
/// pass holds the exclusive lock, so a part only changes when the pass itself
/// folds it; an entry whose size no longer matches is read again. All reads in a
/// pass share one 64 MiB budget.
#[derive(Default)]
struct IdIndex {
    parts: BTreeMap<(String, String), (u64, Vec<String>)>,
    read_bytes: usize,
}
pub const FOLD_BYTES: usize = 8 * 1024 * 1024;
const ARCHIVE_DIR: &str = "archive";
const ARCHIVE_SIBLING_DIR: &str = "ledger-archive";
const FOLD_JOURNAL: &str = "fold.pending";
const FOLD_JOURNAL_TMP: &str = "fold.pending.tmp";
const FOLD_STAGING_EXT: &str = "fold";
/// How long a reader or writer waits for another process's fold or recovery.
#[cfg_attr(not(unix), allow(dead_code))]
const LOCK_WAIT: Duration = Duration::from_secs(10);
const MAX_SCAN_FILES: usize = 16384;
const MAX_SCAN_BYTES: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FoldJournal {
    originals: Vec<String>,
    folded: Vec<String>,
}
struct Pending {
    entry: Entry,
    sealed: bool,
}
pub struct Ledger {
    root: PathBuf,
    pub session: String,
    next: u64,
    pub known: Vec<Entry>,
    pending: Vec<Pending>,
    writers: BTreeMap<String, (u32, Store<Part>)>,
    /// Next part number for a day whose writer was retired by a fold, so a
    /// returning writer never reuses a filename the fold archived.
    next_part: BTreeMap<String, u32>,
    /// Days whose last fold attempt reduced nothing, keyed by their (files, bytes)
    /// so an unchanged day is not re-read at every checkpoint.
    unfoldable: BTreeMap<String, (usize, u64)>,
    /// A read-only audit never folds, recovers or writes.
    read_only: bool,
    /// Set when a save finished an interrupted fold, so the caller rereads
    /// history: the fold may have published groups `known` never saw.
    reread: bool,
    pub warning: String,
    pub complete: bool,
}
impl Ledger {
    /// Whether this app session has recorded any edit yet, saved or waiting.
    pub fn session_recorded(&self) -> bool {
        let own = format!("{}-", self.session);
        self.next > 1
            || !self.pending.is_empty()
            || self.known.iter().any(|e| e.id.starts_with(&own))
    }
    /// Open the ledger for the app: an interrupted fold is recovered and an old
    /// day is folded when the active ledger reaches the threshold.
    pub fn load(root: &Path) -> Self {
        Self::open(root, false)
    }
    /// Open the ledger for an audit such as `check-config`. It reads the same
    /// history the app would count, but never folds, recovers, archives or writes
    /// anything on disk; an interrupted fold is read consistently in place.
    pub fn inspect(root: &Path) -> Self {
        Self::open(root, true)
    }
    fn open(root: &Path, read_only: bool) -> Self {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let session = format!(
            "s{:x}-{:x}-{:x}",
            Utc::now().timestamp_nanos_opt().unwrap_or_default(),
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        );
        let mut s = Self {
            root: fs::canonicalize(root).unwrap_or_else(|_| root.into()),
            session,
            next: 1,
            known: vec![],
            pending: vec![],
            writers: BTreeMap::new(),
            next_part: BTreeMap::new(),
            unfoldable: BTreeMap::new(),
            read_only,
            reread: false,
            warning: String::new(),
            complete: false,
        };
        s.reload();
        s
    }
    /// True once after a save finished an interrupted fold; the caller should
    /// reload. Cleared by reading it and by every reload.
    pub fn take_reread(&mut self) -> bool {
        std::mem::take(&mut self.reread)
    }
    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }
    pub fn pending_entries(&self) -> impl Iterator<Item = &Entry> {
        self.pending.iter().map(|p| &p.entry)
    }
    pub fn observe(
        &mut self,
        now: &Moment,
        source: Source,
        mode: Mode,
        mutation: Mutation,
        activity: Vec<Activity>,
    ) -> Result<()> {
        if mutation.origin == Origin::Programmatic {
            return Ok(());
        }
        now.validate()?;
        source.validate()?;
        if !mutation.counts.input() {
            return Ok(());
        }
        if let Some(p) = self.pending.last_mut().filter(|p| {
            !p.sealed
                && p.entry.date == now.day()
                && p.entry.zone == now.zone
                && p.entry.source == source
                && p.entry.mode == mode
                && p.entry.origin == mutation.origin
        }) {
            p.entry.counts.plus(mutation.counts);
            p.entry.last_at = now.stamp();
            merge_activity(&mut p.entry.activity, activity);
            return Ok(());
        }
        if self.pending.len() >= 4096 {
            bail!(
                "4096 pending operation groups; ledger not recorded; save/retry before continuing metrics"
            );
        }
        let id = format!("{}-{:x}", self.session, self.next);
        self.next = self.next.checked_add(1).context("ledger IDs exhausted")?;
        self.pending.push(Pending {
            entry: Entry {
                id,
                date: now.day(),
                zone: now.zone.clone(),
                first_at: now.stamp(),
                last_at: now.stamp(),
                source,
                mode,
                origin: mutation.origin,
                counts: mutation.counts,
                activity,
            },
            sealed: false,
        });
        Ok(())
    }
    pub fn flush(&mut self) -> Result<usize> {
        for pending in &mut self.pending {
            pending.sealed = true;
        }
        if self.read_only && !self.pending.is_empty() {
            bail!("read-only ledger audit; pending groups retained, nothing written");
        }
        let pending_days: BTreeSet<String> =
            self.pending.iter().map(|p| p.entry.date.clone()).collect();
        let ledger = self.ledger_dir()?;
        // A day with an unfinished fold may still list a part the fold is about
        // to replace with replacements prepared before this write. Finish that
        // fold first, so new groups only ever land in parts recovery keeps.
        if let Some(dir) = &ledger
            && !self.pending.is_empty()
        {
            let marked: Vec<String> = pending_days
                .iter()
                .filter(|day| fs::symlink_metadata(dir.join(day).join(FOLD_JOURNAL)).is_ok())
                .cloned()
                .collect();
            if !marked.is_empty()
                && let Some(_maintenance) = DirLock::acquire(dir, true, false)?
            {
                for day in &marked {
                    let day_path = dir.join(day);
                    if fs::symlink_metadata(day_path.join(FOLD_JOURNAL)).is_ok()
                        && let Err(e) = self.recover_pending_fold(&day_path, day)
                    {
                        // The day can't be read as a whole until recovery
                        // succeeds, so the totals cached earlier are no longer
                        // complete. A later checkpoint rereads them.
                        self.complete = false;
                        self.warning =
                            format!("Ledger unavailable/incomplete: {e:#}; originals preserved");
                        return Err(e.context(format!(
                            "an unfinished ledger fold on {day} could not be finished; pending groups retained"
                        )));
                    }
                    self.reread = true;
                }
                // Writers stay as they are. Below, a writer moves to a new part
                // only when recovery archived its own part unchanged
                // (`writer_retired`); a part recovery left in place keeps the
                // store's check for edits made outside this writer.
            }
            #[cfg(test)]
            if !marked.is_empty() {
                tests::maintenance_attempted();
            }
        }
        // Share the ledger with other readers and writers, never with a fold or
        // recovery that is moving parts of a day this writer may append to.
        // Waiting on, or refusing because of, another copy's fold means parts
        // may be moving: totals cached earlier no longer count as complete.
        let _lock = match &ledger {
            Some(dir) if !self.pending.is_empty() => {
                match DirLock::acquire(dir, false, true).and_then(|lock| {
                    lock.context("ledger maintenance in progress; pending groups retained; retry")
                }) {
                    Ok(lock) => Some(lock),
                    Err(e) => {
                        self.complete = false;
                        return Err(e);
                    }
                }
            }
            _ => None,
        };
        // Under the shared lock no fold can start. A marker still here belongs to
        // a fold another copy of WrOS is about to finish: keep the groups.
        if let Some(dir) = &ledger
            && !self.pending.is_empty()
            && let Some(day) = pending_days
                .iter()
                .find(|day| fs::symlink_metadata(dir.join(day).join(FOLD_JOURNAL)).is_ok())
        {
            self.complete = false;
            bail!(
                "an unfinished ledger fold on {day} must finish before new groups are saved there; pending groups retained; retry"
            );
        }
        let mut written = 0;
        while let Some(entry) = self.pending.first().map(|p| p.entry.clone()) {
            if let Some(old) = self.known.iter().find(|e| e.id == entry.id) {
                if old != &entry {
                    bail!("conflicting existing operation group; all versions retained");
                }
                self.pending.remove(0);
                written += 1;
                continue;
            }
            let day = entry.date.clone();
            if let Some((number, store)) = self.writers.get(&day)
                && self.writer_retired(&day, *number, store)?
            {
                // Another process's fold archived this writer's part unchanged.
                // Continue in a fresh part; an ordinary external edit still
                // fails the store's conflict check below.
                let next = number.checked_add(1).context("ledger parts exhausted")?;
                let store = self.open_part(&day, next)?;
                self.writers.insert(day.clone(), (next, store));
            }
            if !self.writers.contains_key(&day) {
                let part = self.next_part.get(&day).copied().unwrap_or(1);
                let store = self.open_part(&day, part)?;
                self.writers.insert(day.clone(), (part, store));
            }
            if self.writers[&day].1.value.entries.len() >= 128 {
                let next = self.writers[&day]
                    .0
                    .checked_add(1)
                    .context("ledger parts exhausted")?;
                let store = self.open_part(&day, next)?;
                self.writers.insert(day.clone(), (next, store));
                continue;
            }
            // Publish a bounded same-date prefix once, not a full metadata
            // rewrite/fsync for every group. Only dequeue after success. Size
            // rollover also handles long references/activity without requiring
            // exactly 128 records in every part.
            let store = &self.writers[&day].1;
            let room = 128 - store.value.entries.len();
            let mut count = self
                .pending
                .iter()
                .take(room)
                .take_while(|p| {
                    p.entry.date == day && !self.known.iter().any(|e| e.id == p.entry.id)
                })
                .count();
            let planned = loop {
                let mut next = store.value.clone();
                for p in self.pending.iter().take(count) {
                    if let Some(existing) = next.entries.iter().find(|e| e.id == p.entry.id) {
                        if existing != &p.entry {
                            bail!("conflicting operation ID; preserved");
                        }
                    } else {
                        next.entries.push(p.entry.clone());
                    }
                }
                if serde_json::to_vec_pretty(&next)?.len() < statefile::MAX_BYTES {
                    break Some(next);
                }
                if count > 1 {
                    count = count.div_ceil(2);
                    continue;
                }
                if store.value.entries.is_empty() {
                    bail!("operation group exceeds metadata size bound; pending original retained");
                }
                break None;
            };
            let Some(next) = planned else {
                let number = self.writers[&day]
                    .0
                    .checked_add(1)
                    .context("ledger parts exhausted")?;
                let store = self.open_part(&day, number)?;
                self.writers.insert(day, (number, store));
                continue;
            };
            self.writers
                .get_mut(&day)
                .context("ledger writer unavailable")?
                .1
                .update(|part| {
                    *part = next;
                    Ok(())
                })?;
            for pending in self.pending.drain(..count) {
                self.known.push(pending.entry);
            }
            written += count;
        }
        if self.complete {
            self.warning.clear();
        }
        Ok(written)
    }
    /// True only when this writer's published part is gone from the active day
    /// and the day's archive holds exactly the bytes this writer last published,
    /// so maintenance (not an external edit or a deletion) retired it.
    fn writer_retired(&self, day: &str, number: u32, store: &Store<Part>) -> Result<bool> {
        if !store.exists() {
            return Ok(false);
        }
        let name = format!("{}-{number:06}.json", self.session);
        let Some(ledger) = self.ledger_dir()? else {
            return Ok(false);
        };
        let day_path = ledger.join(day);
        match fs::symlink_metadata(day_path.join(&name)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Ok(false),
        }
        if fs::symlink_metadata(day_path.join(FOLD_JOURNAL)).is_ok() {
            return Ok(false);
        }
        let expected = serde_json::to_string_pretty(&store.value)? + "\n";
        let archive_day = archive_dir(&ledger).join(day);
        let Ok(listing) = fs::read_dir(&archive_day) else {
            return Ok(false);
        };
        for file in listing.take(MAX_SCAN_FILES) {
            let file = file?;
            let fname = file.file_name().to_string_lossy().to_string();
            let matches_name = fname == name
                || fname
                    .strip_prefix(&format!("{name}."))
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if !matches_name || !file.file_type()?.is_file() {
                continue;
            }
            let relative = PathBuf::from(format!(
                ".grimoire/writingdeck/{ARCHIVE_SIBLING_DIR}/{day}/{fname}"
            ));
            if statefile::read(&self.root, &relative)?.as_deref() == Some(expected.as_bytes()) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// Drop cached writers for days a local fold rewrote, continuing each in a
    /// new part number instead of failing its next checkpoint.
    fn retire_writers(&mut self, days: &[String]) {
        for day in days {
            if let Some((number, _)) = self.writers.remove(day) {
                self.next_part
                    .insert(day.clone(), number.saturating_add(1).max(1));
            }
        }
    }
    fn open_part(&self, day: &str, number: u32) -> Result<Store<Part>> {
        crate::journal::date(day)?;
        let relative = PathBuf::from(format!(
            ".grimoire/writingdeck/ledger/{day}/{}-{number:06}.json",
            self.session
        ));
        let store = Store::load(
            &self.root,
            &relative,
            Part {
                version: 1,
                session: self.session.clone(),
                part: number,
                entries: vec![],
            },
        )?;
        if store.value.session != self.session
            || store.value.part != number
            || store.value.entries.iter().any(|e| e.date != day)
        {
            bail!("ledger path/identity mismatch; preserved");
        }
        Ok(store)
    }
    pub fn reload(&mut self) {
        self.writers.clear();
        self.reread = false;
        if !self.read_only {
            let today = Local::now().format("%Y-%m-%d").to_string();
            if let Err(e) = self.fold_if_needed(&today) {
                self.complete = false;
                self.warning = format!("Ledger unavailable/incomplete: {e:#}; originals preserved");
                return;
            }
        }
        match self.read_all() {
            Ok(entries) => {
                self.known = entries;
                self.complete = true;
                self.warning.clear();
            }
            Err(e) => {
                self.complete = false;
                self.warning = format!("Ledger unavailable/incomplete: {e:#}; originals preserved");
            }
        }
    }
    /// Fold sealed days strictly before `today` into fewer parts in the existing v1
    /// `Part` format once active files or bytes reach the threshold, archiving originals
    /// under `.grimoire/writingdeck/ledger-archive/<day>/`.
    ///
    /// Only the process holding the ledger's exclusive lock folds or recovers. If
    /// another process holds it, this returns `Ok(false)` and leaves maintenance
    /// to that owner.
    pub fn fold_if_needed(&mut self, today: &str) -> Result<bool> {
        if self.read_only {
            return Ok(false);
        }
        let Some(root) = self.ledger_dir()? else {
            return Ok(false);
        };
        let Some(_lock) = DirLock::acquire(&root, true, false)? else {
            return Ok(false);
        };
        let mut changed: Vec<String> = Vec::new();
        let mut files = 0usize;
        let mut total_bytes = 0usize;
        let mut days = Vec::new();
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ARCHIVE_DIR {
                if entry.file_type()?.is_symlink() || !entry.file_type()?.is_dir() {
                    bail!("invalid ledger archive directory");
                }
                continue;
            }
            if crate::journal::date(&name).is_err()
                || entry.file_type()?.is_symlink()
                || !entry.file_type()?.is_dir()
            {
                continue;
            }
            let day_path = entry.path();
            if fs::symlink_metadata(day_path.join(FOLD_JOURNAL)).is_ok() {
                self.recover_pending_fold(&day_path, &name)?;
                changed.push(name.clone());
            }
            let mut day_files = 0usize;
            let mut day_bytes = 0u64;
            for file in fs::read_dir(&day_path)? {
                let file = file?;
                if file.path().extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let len = file.metadata()?.len();
                files += 1;
                day_files += 1;
                day_bytes = day_bytes.saturating_add(len);
                total_bytes = total_bytes.saturating_add(len as usize);
            }
            if name.as_str() < today
                && day_files > 1
                && self.unfoldable.get(&name) != Some(&(day_files, day_bytes))
            {
                days.push((name, (day_files, day_bytes)));
            }
        }
        if files >= FOLD_FILES || total_bytes >= FOLD_BYTES {
            days.sort();
            let mut ids = IdIndex::default();
            for (day, signature) in days {
                if self.fold_day(&root, &day, &mut ids)? {
                    self.unfoldable.remove(&day);
                    changed.push(day);
                } else {
                    self.unfoldable.insert(day, signature);
                }
            }
        }
        let folded_any = !changed.is_empty();
        self.retire_writers(&changed);
        Ok(folded_any)
    }
    /// Fold all sealed days strictly before `today` regardless of threshold.
    /// Returns true if any day was folded or recovered, and false without
    /// touching anything if another process is maintaining the ledger.
    pub fn fold_old_parts(&mut self, today: &str) -> Result<bool> {
        crate::journal::date(today)?;
        if self.read_only {
            bail!("read-only ledger audit; nothing folded");
        }
        let Some(root) = self.ledger_dir()? else {
            return Ok(false);
        };
        let Some(_lock) = DirLock::acquire(&root, true, false)? else {
            return Ok(false);
        };
        let mut days = Vec::new();
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if name == ARCHIVE_DIR {
                if entry.file_type()?.is_symlink() || !entry.file_type()?.is_dir() {
                    bail!("invalid ledger archive directory");
                }
                continue;
            }
            if crate::journal::date(&name).is_err()
                || entry.file_type()?.is_symlink()
                || !entry.file_type()?.is_dir()
            {
                continue;
            }
            if name.as_str() < today {
                days.push(name);
            }
        }
        days.sort();
        let mut changed = Vec::new();
        let mut ids = IdIndex::default();
        for day in days {
            if self.fold_day(&root, &day, &mut ids)? {
                changed.push(day);
            }
        }
        let folded_any = !changed.is_empty();
        self.retire_writers(&changed);
        Ok(folded_any)
    }
    /// Fold one day in bounded batches. The caller holds the exclusive lock.
    fn fold_day(&self, ledger_root: &Path, day: &str, ids: &mut IdIndex) -> Result<bool> {
        let day_path = ledger_root.join(day);
        if fs::symlink_metadata(day_path.join(FOLD_JOURNAL)).is_ok() {
            self.recover_pending_fold(&day_path, day)?;
            return Ok(true);
        }
        remove_unpublished_staging(&day_path)?;
        let mut folded_any = false;
        // Every successful batch strictly reduces the day's part count, so this
        // ends; the bound only guards against a directory changing underneath.
        for _ in 0..MAX_SCAN_FILES {
            if !self.fold_batch(ledger_root, &day_path, day, ids)? {
                break;
            }
            folded_any = true;
        }
        Ok(folded_any)
    }
    /// Fold the first files of a day that fit the scan budgets. Sizes are charged
    /// before any part is read, and again as bytes are read.
    fn fold_batch(
        &self,
        ledger_root: &Path,
        day_path: &Path,
        day: &str,
        ids: &mut IdIndex,
    ) -> Result<bool> {
        let mut listed: Vec<(String, u64)> = Vec::new();
        for file in fs::read_dir(day_path)? {
            let file = file?;
            if file.path().extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if file.file_type()?.is_symlink() || !file.file_type()?.is_file() {
                bail!("invalid ledger part file");
            }
            let name = file.file_name().to_string_lossy().to_string();
            if !part_filename(&name) {
                bail!("unrecognized ledger part name; originals preserved");
            }
            listed.push((name, file.metadata()?.len()));
        }
        listed.sort();
        let mut originals: Vec<String> = Vec::new();
        let mut planned_bytes = 0u64;
        for (name, len) in listed {
            if originals.len() >= MAX_SCAN_FILES
                || planned_bytes.saturating_add(len) > MAX_SCAN_BYTES as u64
            {
                break;
            }
            planned_bytes += len;
            originals.push(name);
        }
        if originals.len() <= 1 {
            return Ok(false);
        }
        let mut read: Vec<(String, Vec<Entry>)> = Vec::new();
        let mut as_read: BTreeMap<String, crate::sync::Fingerprint> = BTreeMap::new();
        let mut seen_ids = BTreeSet::new();
        let mut read_bytes = 0usize;
        for name in &originals {
            let relative = PathBuf::from(format!(".grimoire/writingdeck/ledger/{day}/{name}"));
            let bytes = statefile::read(&self.root, &relative)?
                .context("ledger part disappeared while folding")?;
            read_bytes += bytes.len();
            if read_bytes > MAX_SCAN_BYTES {
                bail!(
                    "ledger day grew past the 64 MiB fold budget while folding; originals preserved"
                );
            }
            as_read.insert(name.clone(), crate::sync::Fingerprint::of_bytes(&bytes));
            let part: Part = serde_json::from_slice(&bytes)?;
            part.validate()?;
            let expected = format!("{}-{:06}.json", part.session, part.part);
            if *name != expected {
                bail!("ledger filename/receipt mismatch");
            }
            for entry in &part.entries {
                if entry.date != day || !seen_ids.insert(entry.id.clone()) {
                    bail!("ledger dates or IDs conflict; no total guessed");
                }
            }
            read.push((name.clone(), part.entries));
        }
        // Folding renames every ID in the batch, so a duplicate elsewhere must be
        // found now; afterwards nothing would show the conflict.
        self.check_ids_outside_batch(ledger_root, day, &originals, &seen_ids, ids)?;
        // Choose a unique session prefix for the folded parts that doesn't collide
        // with any existing file in the day directory or archive.
        let fold_session = unique_fold_session(ledger_root, day_path, day);
        let Some(plan) = plan_fold(day, &read, &fold_session)? else {
            return Ok(false);
        };
        let FoldPlan { parts, journal } = plan;
        let originals = journal.originals.clone();
        let folded_names = journal.folded.clone();
        // Check the archive destination before anything is written or moved.
        let archive_day = self.checked_archive_day(day)?;
        // Step 1: Write all folded parts to fresh staging files (.json.fold) and fsync them.
        let mut published = Vec::new();
        for (name, part) in &parts {
            part.validate()?;
            let bytes = serde_json::to_vec_pretty(part)?;
            let staging = day_path.join(format!("{name}.{FOLD_STAGING_EXT}"));
            write_new_synced(&staging, &bytes)?;
            let part_ids = part.entries.iter().map(|e| e.id.clone()).collect();
            published.push((name.clone(), bytes.len() as u64, part_ids));
        }
        fsync_dir(day_path)?;
        // Step 2: Publish the complete fold journal atomically (written and synced
        // under a temporary name, then renamed) before any original moves. The
        // plan already checked that the marker fits the reader's bound.
        let journal_path = day_path.join(FOLD_JOURNAL);
        let journal_tmp = day_path.join(FOLD_JOURNAL_TMP);
        write_new_synced(&journal_tmp, &serde_json::to_vec_pretty(&journal)?)?;
        fs::rename(&journal_tmp, &journal_path)?;
        fsync_dir(day_path)?;
        // Step 3: Move originals into ledger-archive/<day>/ beside ledger/ (never
        // deleting them). A writer that doesn't take the ledger lock (rc35) may
        // still append to a part after it was read; such a part must never be
        // archived out of the active history. Each original must still be what
        // the plan read, and none may reappear once moved; otherwise the fold of
        // this day is rolled back and left for a later pass.
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut changed = false;
        for name in &originals {
            #[cfg(test)]
            tests::before_archiving(day_path, Some(name));
            let from = day_path.join(name);
            if !regular_file(&from)? {
                continue;
            }
            let now = fs::read(&from).map(|b| crate::sync::Fingerprint::of_bytes(&b));
            if now.ok().as_ref() != as_read.get(name) {
                changed = true;
                break;
            }
            let to = unique_archive_dest(&archive_day, name);
            fs::rename(&from, &to)?;
            moved.push((from, to));
        }
        #[cfg(test)]
        tests::before_archiving(day_path, None);
        if !changed {
            for (from, to) in &moved {
                let archived = fs::read(to).map(|b| crate::sync::Fingerprint::of_bytes(&b));
                let name = from.file_name().map(|n| n.to_string_lossy().to_string());
                let planned = name.as_ref().and_then(|n| as_read.get(n));
                if fs::symlink_metadata(from).is_ok() || archived.ok().as_ref() != planned {
                    changed = true;
                    break;
                }
            }
        }
        if changed {
            self.roll_back_fold(day_path, &archive_day, &moved, &folded_names)?;
            return Ok(false);
        }
        fsync_dir(&archive_day)?;
        fsync_dir(day_path)?;
        // Step 4: Rename staged folded parts into place (.json). Every replacement
        // must be staged or already committed; otherwise the marker stays and the
        // ledger reads as incomplete rather than short.
        commit_staged(day_path, &folded_names)?;
        fsync_dir(day_path)?;
        // Step 5: Remove the pending journal marker.
        fs::remove_file(&journal_path)?;
        fsync_dir(day_path)?;
        // The pass's index learns the committed parts without reading them back;
        // the archived originals are no longer listed, so they are never asked.
        for (name, len, part_ids) in published {
            ids.parts.insert((day.to_owned(), name), (len, part_ids));
        }
        Ok(true)
    }
    /// Undo a fold that found an original changed while it was archiving: put
    /// every moved original back (a part that reappeared in the day stays as
    /// the newer copy), then drop the replacements and the marker.
    fn roll_back_fold(
        &self,
        day_path: &Path,
        archive_day: &Path,
        moved: &[(PathBuf, PathBuf)],
        folded: &[String],
    ) -> Result<()> {
        for (from, to) in moved.iter().rev() {
            if fs::symlink_metadata(from).is_err() {
                fs::rename(to, from)?;
            }
        }
        fsync_dir(day_path)?;
        fsync_dir(archive_day)?;
        for name in folded {
            let staging = day_path.join(format!("{name}.{FOLD_STAGING_EXT}"));
            if regular_file(&staging)? {
                fs::remove_file(&staging)?;
            }
        }
        fs::remove_file(day_path.join(FOLD_JOURNAL))?;
        fsync_dir(day_path)?;
        Ok(())
    }
    /// Finish or roll back an interrupted fold. The caller holds the exclusive
    /// lock, so the fold being recovered cannot still be running elsewhere.
    fn recover_pending_fold(&self, day_path: &Path, day: &str) -> Result<()> {
        // Recovery removes and moves files inside the day, so the day must be a
        // real directory under the checked ledger root, as project-open
        // maintenance requires. A linked day keeps every file; a writer keeps
        // its queued groups.
        self.checked_day(day_path, day)?;
        let journal_path = day_path.join(FOLD_JOURNAL);
        let journal = match load_journal(day_path)? {
            None => return Ok(()),
            Some(Marker::Unpublished) => {
                // A marker that does not parse was never published: this build
                // publishes it atomically, and earlier builds synced the whole
                // marker before moving any original. So every original is still
                // in place; drop the staging and read the originals.
                remove_unpublished_staging(day_path)?;
                fs::remove_file(&journal_path)?;
                fsync_dir(day_path)?;
                return Ok(());
            }
            Some(Marker::Published(journal)) => journal,
        };
        let mut all_originals_present = true;
        for name in &journal.originals {
            if !regular_file(&day_path.join(name))? {
                all_originals_present = false;
            }
        }
        if all_originals_present {
            for folded in &journal.folded {
                let staging = day_path.join(format!("{folded}.{FOLD_STAGING_EXT}"));
                if regular_file(&staging)? {
                    fs::remove_file(&staging)?;
                }
            }
            fs::remove_file(&journal_path)?;
            fsync_dir(day_path)?;
            return Ok(());
        }
        // Some originals were archived. Before moving anything else, every
        // replacement must exist and read as a valid part of this day; otherwise
        // keep the marker and report incomplete.
        for folded in &journal.folded {
            let staging = format!("{folded}.{FOLD_STAGING_EXT}");
            let name = if regular_file(&day_path.join(folded))? {
                folded.clone()
            } else if regular_file(&day_path.join(&staging))? {
                staging
            } else {
                bail!(
                    "interrupted ledger fold is missing replacement {folded}; marker and archived originals kept"
                );
            };
            self.check_replacement(day, folded, &name).with_context(|| {
                format!(
                    "interrupted ledger fold replacement {folded} is unreadable; marker and archived originals kept"
                )
            })?;
        }
        let archive_day = self.checked_archive_day(day)?;
        for name in &journal.originals {
            let from = day_path.join(name);
            if regular_file(&from)? {
                let to = unique_archive_dest(&archive_day, name);
                fs::rename(&from, &to)?;
            }
        }
        fsync_dir(&archive_day)?;
        commit_staged(day_path, &journal.folded)?;
        fs::remove_file(&journal_path)?;
        fsync_dir(day_path)?;
        Ok(())
    }
    /// The day directory through the checked store's path rules: no linked or
    /// special component from the project root to the day's marker.
    fn checked_day(&self, day_path: &Path, day: &str) -> Result<()> {
        crate::journal::date(day)?;
        let marker = PathBuf::from(format!(".grimoire/writingdeck/ledger/{day}/{FOLD_JOURNAL}"));
        statefile::checked(&self.root, &marker)
            .context("linked or special ledger day refused; its files were not touched")?;
        if !fs::symlink_metadata(day_path)?.is_dir() {
            bail!("linked or special ledger day refused; its files were not touched");
        }
        Ok(())
    }
    /// `.grimoire/writingdeck/ledger-archive/<day>`, refusing a linked or special
    /// archive directory or day directory both before and after creating them.
    fn checked_archive_day(&self, day: &str) -> Result<PathBuf> {
        crate::journal::date(day)?;
        let probe = PathBuf::from(format!(
            ".grimoire/writingdeck/{ARCHIVE_SIBLING_DIR}/{day}/probe.json"
        ));
        let checked =
            statefile::checked(&self.root, &probe).context("ledger archive destination refused")?;
        let dir = checked
            .parent()
            .context("missing ledger archive directory")?
            .to_path_buf();
        crate::project::room_for(&self.root, &checked)?;
        statefile::checked(&self.root, &probe).context("ledger archive destination refused")?;
        if !fs::symlink_metadata(&dir)?.is_dir() {
            bail!("ledger archive destination refused");
        }
        Ok(dir)
    }
    /// A replacement `folded` (stored as `stored`, staged or committed) must be a
    /// bounded v1 part whose session and number match its name and whose entries
    /// all belong to `day`.
    fn check_replacement(&self, day: &str, folded: &str, stored: &str) -> Result<()> {
        let relative = PathBuf::from(format!(".grimoire/writingdeck/ledger/{day}/{stored}"));
        let bytes = statefile::read(&self.root, &relative)?.context("replacement disappeared")?;
        let part: Part = serde_json::from_slice(&bytes)?;
        part.validate()?;
        if format!("{}-{:06}.json", part.session, part.part) != folded
            || part.entries.iter().any(|e| e.date != day)
        {
            bail!("replacement name, part or day mismatch");
        }
        Ok(())
    }
    /// Folding gives the batch new IDs. Any active part outside the batch whose
    /// session could have written one of the batch's IDs is read, and a shared ID
    /// stops the fold with the same conflict a ledger read reports.
    fn check_ids_outside_batch(
        &self,
        ledger_root: &Path,
        day: &str,
        batch: &[String],
        ids: &BTreeSet<String>,
        index: &mut IdIndex,
    ) -> Result<()> {
        let batch: BTreeSet<&str> = batch.iter().map(String::as_str).collect();
        for dir in fs::read_dir(ledger_root)? {
            let dir = dir?;
            let other = dir.file_name().to_string_lossy().to_string();
            if crate::journal::date(&other).is_err()
                || dir.file_type()?.is_symlink()
                || !dir.file_type()?.is_dir()
            {
                continue;
            }
            for file in fs::read_dir(dir.path())? {
                let file = file?;
                let fname = file.file_name().to_string_lossy().to_string();
                let part_name = fname
                    .strip_suffix(&format!(".{FOLD_STAGING_EXT}"))
                    .unwrap_or(&fname);
                if !part_filename(part_name) || (other == day && batch.contains(fname.as_str())) {
                    continue;
                }
                let Some((session, _)) = part_name
                    .strip_suffix(".json")
                    .and_then(|s| s.rsplit_once('-'))
                else {
                    continue;
                };
                let prefix = format!("{session}-");
                if !ids
                    .range(prefix.clone()..)
                    .next()
                    .is_some_and(|id| id.starts_with(&prefix))
                {
                    continue;
                }
                let key = (other.clone(), fname.clone());
                let len = file.metadata()?.len();
                if index.parts.get(&key).is_none_or(|(known, _)| *known != len) {
                    let relative =
                        PathBuf::from(format!(".grimoire/writingdeck/ledger/{other}/{fname}"));
                    let bytes = statefile::read(&self.root, &relative)?
                        .context("ledger part disappeared while folding")?;
                    #[cfg(test)]
                    tests::outside_part_read();
                    index.read_bytes = index.read_bytes.saturating_add(bytes.len());
                    if index.read_bytes > MAX_SCAN_BYTES {
                        bail!(
                            "operation IDs outside the fold could not be checked within the 64 MiB budget; originals preserved"
                        );
                    }
                    let part: Part = serde_json::from_slice(&bytes).context(
                        "ledger part outside the fold is unreadable; originals preserved",
                    )?;
                    let part_ids = part.entries.into_iter().map(|e| e.id).collect();
                    index
                        .parts
                        .insert(key.clone(), (bytes.len() as u64, part_ids));
                }
                let (_, part_ids) = &index.parts[&key];
                if part_ids.iter().any(|id| ids.contains(id)) {
                    bail!("ledger dates or IDs conflict; no total guessed; originals preserved");
                }
            }
        }
        Ok(())
    }
    fn ledger_dir(&self) -> Result<Option<PathBuf>> {
        let probe = statefile::checked(
            &self.root,
            Path::new(".grimoire/writingdeck/ledger/probe.json"),
        )?;
        let root = probe.parent().context("missing ledger directory")?;
        if !root.exists() {
            return Ok(None);
        }
        Ok(Some(root.to_path_buf()))
    }
    /// Read every active part. Holds the shared lock, so a fold or recovery in
    /// another process is either finished or not started, never half seen. An
    /// interrupted fold is read in place without changing anything. Every listed
    /// file counts toward the scan bound, whichever branch reads it.
    fn read_all(&self) -> Result<Vec<Entry>> {
        let Some(root) = self.ledger_dir()? else {
            return Ok(vec![]);
        };
        let _lock = DirLock::acquire(&root, false, true)?.context(
            "ledger maintenance in progress; history unavailable for now, not zero; retry",
        )?;
        let mut out = Vec::new();
        let mut ids = BTreeSet::new();
        let mut files = 0;
        let mut total_bytes = 0;
        for (day_count, day) in fs::read_dir(&root)?.enumerate() {
            if day_count >= MAX_SCAN_FILES {
                bail!("ledger date directory bound exceeded; history unavailable, not zero");
            }
            let day = day?;
            let name = day.file_name().to_string_lossy().to_string();
            if name == ARCHIVE_DIR {
                if day.file_type()?.is_symlink() || !day.file_type()?.is_dir() {
                    bail!("invalid ledger archive directory");
                }
                continue;
            }
            if crate::journal::date(&name).is_err() {
                if day.file_type()?.is_dir()
                    || day.file_type()?.is_symlink()
                    || day.path().extension().is_some_and(|e| e == "json")
                {
                    bail!(
                        "unrecognized ledger entry; originals preserved; no complete total assumed"
                    );
                }
                continue;
            }
            if day.file_type()?.is_symlink() || !day.file_type()?.is_dir() {
                bail!("invalid ledger date directory");
            }
            let day_path = day.path();
            let mut json: Vec<String> = Vec::new();
            let mut staged: BTreeSet<String> = BTreeSet::new();
            for file in fs::read_dir(&day_path)? {
                let file = file?;
                files += 1;
                if files > MAX_SCAN_FILES {
                    bail!(
                        "ledger history exceeds bounded scan; narrow/archive with originals retained"
                    );
                }
                let fname = file.file_name().to_string_lossy().to_string();
                match file.path().extension().and_then(|e| e.to_str()) {
                    Some("json") => json.push(fname),
                    Some(FOLD_STAGING_EXT) if file.file_type()?.is_file() => {
                        staged.insert(fname);
                    }
                    _ => {}
                }
            }
            let present: BTreeSet<&str> = json.iter().map(String::as_str).collect();
            // If a fold was interrupted, read consistently from either the intact
            // originals or the staged/committed folded parts, never both and never neither.
            let mut to_read: Vec<(String, PathBuf)> = Vec::new();
            match load_journal(&day_path)? {
                Some(Marker::Published(journal)) => {
                    if journal
                        .originals
                        .iter()
                        .all(|n| present.contains(n.as_str()))
                    {
                        for orig in &journal.originals {
                            to_read.push((orig.clone(), day_path.join(orig)));
                        }
                    } else {
                        for folded in &journal.folded {
                            let staging = format!("{folded}.{FOLD_STAGING_EXT}");
                            if present.contains(folded.as_str()) {
                                to_read.push((folded.clone(), day_path.join(folded)));
                            } else if staged.contains(&staging) {
                                to_read.push((folded.clone(), day_path.join(staging)));
                            } else {
                                bail!("interrupted ledger fold missing part {folded}");
                            }
                        }
                    }
                    // Include any unrelated parts that were not part of the interrupted fold.
                    let orig_set: BTreeSet<&str> =
                        journal.originals.iter().map(String::as_str).collect();
                    let fold_set: BTreeSet<&str> =
                        journal.folded.iter().map(String::as_str).collect();
                    for fname in &json {
                        if !orig_set.contains(fname.as_str()) && !fold_set.contains(fname.as_str())
                        {
                            to_read.push((fname.clone(), day_path.join(fname)));
                        }
                    }
                }
                // An unpublished marker means no original moved: read the parts as they are.
                Some(Marker::Unpublished) | None => {
                    for fname in &json {
                        to_read.push((fname.clone(), day_path.join(fname)));
                    }
                }
            }
            for (expected_name, path) in to_read {
                let relative = path.strip_prefix(&self.root)?.to_path_buf();
                let bytes =
                    statefile::read(&self.root, &relative)?.context("ledger part disappeared")?;
                total_bytes += bytes.len();
                if total_bytes > MAX_SCAN_BYTES {
                    bail!("ledger history exceeds 64 MiB scan");
                }
                let part: Part = serde_json::from_slice(&bytes)?;
                part.validate()?;
                let expected = format!("{}-{:06}.json", part.session, part.part);
                if expected_name != expected {
                    bail!("ledger filename/receipt mismatch");
                }
                for entry in part.entries {
                    if entry.date != name || !ids.insert(entry.id.clone()) {
                        bail!("ledger dates or IDs conflict; no total guessed");
                    }
                    out.push(entry);
                }
            }
        }
        Ok(out)
    }
}

/// Advisory lock on the active ledger directory itself. Readers and writers
/// share it; fold and recovery take it exclusively, so one process at a time
/// owns maintenance and readers never see a half-moved fold. Locking the
/// directory creates no file, so a read-only audit leaves the project unchanged.
struct DirLock {
    _file: Option<fs::File>,
}
impl DirLock {
    /// `wait` retries for up to `LOCK_WAIT`; otherwise one attempt. `None` means
    /// another process holds a conflicting lock.
    #[cfg(unix)]
    fn acquire(dir: &Path, exclusive: bool, wait: bool) -> Result<Option<Self>> {
        use std::os::unix::io::AsRawFd;
        if !fs::symlink_metadata(dir)?.is_dir() {
            bail!("invalid ledger directory");
        }
        let file = fs::File::open(dir)?;
        let op = if exclusive {
            libc::LOCK_EX
        } else {
            libc::LOCK_SH
        } | libc::LOCK_NB;
        let deadline = Instant::now() + LOCK_WAIT;
        loop {
            // SAFETY: flock on a descriptor this function owns; no memory is shared.
            if unsafe { libc::flock(file.as_raw_fd(), op) } == 0 {
                return Ok(Some(Self { _file: Some(file) }));
            }
            let err = std::io::Error::last_os_error();
            match err.kind() {
                std::io::ErrorKind::Interrupted => continue,
                std::io::ErrorKind::WouldBlock => {}
                _ => return Err(err).context("ledger lock"),
            }
            if !wait || Instant::now() >= deadline {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    /// No advisory directory lock off Unix, where WrOS doesn't ship. Rather than
    /// pretend to lock, maintenance is never granted there: nothing folds or
    /// recovers a fold, so a reader can't see a day half moved. Shared access
    /// (reading and saving new groups) needs no lock without maintenance.
    #[cfg(not(unix))]
    fn acquire(dir: &Path, exclusive: bool, _wait: bool) -> Result<Option<Self>> {
        if !fs::symlink_metadata(dir)?.is_dir() {
            bail!("invalid ledger directory");
        }
        if exclusive {
            return Ok(None);
        }
        Ok(Some(Self { _file: None }))
    }
}

/// A program WrOS starts has every open file for an instant, so closing this one isn't enough to let
/// go of the lock at once.
#[cfg(unix)]
impl Drop for DirLock {
    fn drop(&mut self) {
        if let Some(file) = &self._file {
            let _ = file.unlock();
        }
    }
}

/// A day's fold marker as found on disk.
enum Marker {
    /// Parsed and validated; originals may already have moved.
    Published(FoldJournal),
    /// Present but not a complete marker, so no original moved.
    Unpublished,
}
impl FoldJournal {
    /// Every name must be one canonical part filename in the same day directory:
    /// no separators, no `..`, no duplicates, and the folded parts must share one
    /// session distinct from every original.
    fn validate(&self) -> Result<()> {
        if self.originals.len() < 2
            || self.originals.len() > MAX_SCAN_FILES
            || self.folded.is_empty()
            || self.folded.len() >= self.originals.len()
        {
            bail!("invalid ledger fold marker; originals preserved");
        }
        let mut names = BTreeSet::new();
        for name in self.originals.iter().chain(&self.folded) {
            if !part_filename(name) || !names.insert(name.as_str()) {
                bail!("invalid ledger fold marker name; originals preserved");
            }
        }
        let session = |n: &str| n.rsplit_once('-').map(|(s, _)| s.to_owned());
        let fold_session = session(&self.folded[0]);
        if self.folded.iter().any(|n| session(n) != fold_session)
            || self.originals.iter().any(|n| session(n) == fold_session)
        {
            bail!("invalid ledger fold marker sessions; originals preserved");
        }
        Ok(())
    }
}

/// The one bounded, no-link loader for a day's fold marker, shared by reading
/// and recovery.
fn load_journal(day_path: &Path) -> Result<Option<Marker>> {
    let path = day_path.join(FOLD_JOURNAL);
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !meta.is_file() {
        bail!("ledger fold marker is not a regular file; originals preserved");
    }
    let mut bytes = Vec::new();
    fs::File::open(&path)?
        .take(statefile::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > statefile::MAX_BYTES {
        bail!("ledger fold marker exceeds 1 MiB; originals preserved");
    }
    let Ok(journal) = serde_json::from_slice::<FoldJournal>(&bytes) else {
        return Ok(Some(Marker::Unpublished));
    };
    journal.validate()?;
    Ok(Some(Marker::Published(journal)))
}

/// `<session>-<part>.json`, where the session is a ledger identifier and the
/// part a canonical non-zero number of at least six digits.
fn part_filename(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    let Some((session, number)) = stem.rsplit_once('-') else {
        return false;
    };
    identifier(session)
        && number.len() >= 6
        && number.bytes().all(|b| b.is_ascii_digit())
        && number
            .parse::<u32>()
            .is_ok_and(|n| n > 0 && format!("{n:06}") == number)
}

/// True for an ordinary file; false when absent; an error for a link or a
/// special file, which is never moved or removed.
fn regular_file(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => bail!("ledger path is a link or special file; preserved"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Move every staged replacement into place. Fails, keeping the marker, if any
/// replacement is neither staged nor already committed.
fn commit_staged(day_path: &Path, folded: &[String]) -> Result<()> {
    for name in folded {
        let staging = day_path.join(format!("{name}.{FOLD_STAGING_EXT}"));
        let final_path = day_path.join(name);
        if regular_file(&final_path)? {
            continue;
        }
        if !regular_file(&staging)? {
            bail!("ledger fold replacement {name} missing; marker kept, ledger incomplete");
        }
        fs::rename(&staging, &final_path)?;
    }
    Ok(())
}

/// With no marker present, staged parts and a marker draft belong to a fold that
/// never published, so no original moved. Remove only those ordinary files.
fn remove_unpublished_staging(day_path: &Path) -> Result<()> {
    for file in fs::read_dir(day_path)? {
        let file = file?;
        let name = file.file_name().to_string_lossy().to_string();
        let staged = name
            .strip_suffix(&format!(".{FOLD_STAGING_EXT}"))
            .is_some_and(part_filename);
        if (staged || name == FOLD_JOURNAL_TMP) && file.file_type()?.is_file() {
            fs::remove_file(file.path())?;
        }
    }
    Ok(())
}

/// What a fold batch will publish: the replacement parts and the marker naming
/// the originals they replace.
struct FoldPlan {
    parts: Vec<(String, Part)>,
    journal: FoldJournal,
}

/// Plan a fold of a prefix of `read` (each original's name and entries). The
/// plan always reduces the file count and its marker always fits the 1 MiB bound
/// the marker reader enforces, so a crash after publishing it stays recoverable;
/// a marker that would not fit shrinks the batch. Originals with no entries fold
/// into one valid empty part. `None` means no prefix reduces anything.
fn plan_fold(
    day: &str,
    read: &[(String, Vec<Entry>)],
    fold_session: &str,
) -> Result<Option<FoldPlan>> {
    let mut take = read.len();
    loop {
        if take <= 1 {
            return Ok(None);
        }
        let originals: Vec<String> = read[..take].iter().map(|(n, _)| n.clone()).collect();
        let merged = merge_entries(read[..take].iter().flat_map(|(_, e)| e.iter().cloned()));
        let mut parts: Vec<(String, Part)> = Vec::new();
        let mut current: Vec<Entry> = Vec::new();
        let mut part_no = 1u32;
        let mut seq = 1u64;
        let sealed = |part_no: u32, entries: Vec<Entry>| Part {
            version: 1,
            session: fold_session.to_owned(),
            part: part_no,
            entries,
        };
        for mut entry in merged {
            entry.id = format!("{fold_session}-{seq:x}");
            seq = seq.checked_add(1).context("folded ledger IDs exhausted")?;
            entry.validate()?;
            current.push(entry);
            let candidate = sealed(part_no, current.clone());
            let fits = current.len() <= 128
                && serde_json::to_vec_pretty(&candidate)?.len() < statefile::MAX_BYTES;
            if !fits {
                let last = current.pop().context("empty folded part")?;
                if current.is_empty() {
                    bail!("single ledger entry exceeds metadata size bound while folding");
                }
                parts.push((
                    format!("{fold_session}-{part_no:06}.json"),
                    sealed(part_no, std::mem::take(&mut current)),
                ));
                part_no = part_no
                    .checked_add(1)
                    .context("folded ledger parts exhausted")?;
                current.push(last);
            }
        }
        // Empty originals still fold, into one empty part, so they never leave
        // the marker without a replacement.
        if !current.is_empty() || parts.is_empty() {
            parts.push((
                format!("{fold_session}-{part_no:06}.json"),
                sealed(part_no, current),
            ));
        }
        // Only commit if folding actually reduces the number of files.
        if parts.len() >= originals.len() {
            return Ok(None);
        }
        for (_, part) in &parts {
            part.validate()?;
            if part.entries.iter().any(|e| e.date != day) {
                bail!("folded ledger entry outside its day");
            }
        }
        let journal = FoldJournal {
            originals,
            folded: parts.iter().map(|(name, _)| name.clone()).collect(),
        };
        journal.validate()?;
        let marker = serde_json::to_vec_pretty(&journal)?.len();
        if marker <= statefile::MAX_BYTES {
            return Ok(Some(FoldPlan { parts, journal }));
        }
        // Scale the batch to the bound, with a margin, and always shrink.
        let scaled =
            (take as u128 * statefile::MAX_BYTES as u128 * 9 / (marker as u128 * 10)) as usize;
        take = scaled.min(take - 1);
    }
}

fn unique_fold_session(ledger_root: &Path, day_path: &Path, day: &str) -> String {
    static FOLD_SERIAL: AtomicU64 = AtomicU64::new(0);
    let archive_day = archive_dir(ledger_root).join(day);
    loop {
        let candidate = format!(
            "f{:x}-{:x}-{:x}",
            Utc::now().timestamp_nanos_opt().unwrap_or_default(),
            std::process::id(),
            FOLD_SERIAL.fetch_add(1, Ordering::Relaxed)
        );
        let part_name = format!("{candidate}-000001.json");
        if fs::symlink_metadata(day_path.join(&part_name)).is_err()
            && fs::symlink_metadata(archive_day.join(&part_name)).is_err()
        {
            return candidate;
        }
    }
}

fn archive_dir(ledger_root: &Path) -> PathBuf {
    ledger_root
        .parent()
        .unwrap_or(ledger_root)
        .join(ARCHIVE_SIBLING_DIR)
}

fn unique_archive_dest(archive_day: &Path, name: &str) -> PathBuf {
    let taken = |p: &Path| fs::symlink_metadata(p).is_ok();
    let dest = archive_day.join(name);
    if !taken(&dest) {
        return dest;
    }
    for n in 2.. {
        let alt = archive_day.join(format!("{name}.{n}"));
        if !taken(&alt) {
            return alt;
        }
    }
    unreachable!("exhausted archive filename suffixes")
}

/// Create a new file (never following or replacing an existing path), write and
/// sync it.
fn write_new_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

#[cfg(unix)]
fn fsync_dir(dir: &Path) -> Result<()> {
    let f = fs::File::open(dir)?;
    f.sync_all()?;
    Ok(())
}
/// Directories can't be opened as files or synced this way off Unix.
#[cfg(not(unix))]
fn fsync_dir(_dir: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
thread_local! {
    static MERGE_CANDIDATES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many of a key's newest groups an entry is offered to while folding.
const MERGE_WINDOW: usize = 4;

/// Combine entries that share date, zone, source, mode and origin, keeping every
/// counter and activity total. Entries are indexed by that key, and each entry
/// is offered only to the newest `MERGE_WINDOW` groups of its key, so the work
/// stays linear even when many groups of one key are full.
fn merge_entries(entries: impl IntoIterator<Item = Entry>) -> Vec<Entry> {
    let mut merged: Vec<Entry> = Vec::new();
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    for entry in entries {
        let key = serde_json::to_string(&(
            &entry.date,
            &entry.zone,
            &entry.source,
            entry.mode,
            entry.origin,
        ))
        .unwrap_or_default();
        let bucket = index.entry(key).or_default();
        // Only the newest few groups of a key are candidates. A group that can't
        // take an entry is soon pushed out by the group that entry starts, so full
        // groups never make the search grow with the batch.
        let target = bucket.iter().rev().take(MERGE_WINDOW).copied().find(|&i| {
            #[cfg(test)]
            MERGE_CANDIDATES.with(|c| c.set(c.get() + 1));
            let existing = &merged[i];
            can_merge_counts(&existing.counts, &entry.counts)
                && can_merge_activity(&existing.activity, &entry.activity)
        });
        let Some(i) = target else {
            bucket.push(merged.len());
            merged.push(entry);
            continue;
        };
        let target = &mut merged[i];
        target.counts.plus(entry.counts);
        merge_activity(&mut target.activity, entry.activity);
        if let (Ok(old_first), Ok(new_first)) = (
            DateTime::parse_from_rfc3339(&target.first_at),
            DateTime::parse_from_rfc3339(&entry.first_at),
        ) && new_first < old_first
        {
            target.first_at = entry.first_at;
        }
        if let (Ok(old_last), Ok(new_last)) = (
            DateTime::parse_from_rfc3339(&target.last_at),
            DateTime::parse_from_rfc3339(&entry.last_at),
        ) && new_last > old_last
        {
            target.last_at = entry.last_at;
        }
    }
    merged
}

fn can_merge_counts(a: &Counts, b: &Counts) -> bool {
    const MAX_COUNT: u64 = 1_000_000_000_000;
    const MAX_OPS: u64 = 1_000_000_000;
    [
        (a.added, b.added),
        (a.removed, b.removed),
        (a.foot_added, b.foot_added),
        (a.foot_removed, b.foot_removed),
        (a.to_footnote, b.to_footnote),
        (a.from_footnote, b.from_footnote),
        (a.to_excluded, b.to_excluded),
        (a.from_excluded, b.from_excluded),
        (a.foot_to_excluded, b.foot_to_excluded),
        (a.excluded_to_foot, b.excluded_to_foot),
        (a.gaps, b.gaps),
        (a.inserted_chars, b.inserted_chars),
        (a.deleted_chars, b.deleted_chars),
    ]
    .into_iter()
    .all(|(x, y)| x.checked_add(y).is_some_and(|sum| sum <= MAX_COUNT))
        && a.operations
            .checked_add(b.operations)
            .is_some_and(|sum| sum <= MAX_OPS)
}

fn can_merge_activity(target: &[Activity], more: &[Activity]) -> bool {
    const MAX_MS: u64 = 31_622_400_000;
    let mut simulated = target.to_vec();
    for a in more {
        if let Some(old) = simulated.iter_mut().find(|b| {
            b.date == a.date
                && b.zone == a.zone
                && b.typed_pair == a.typed_pair
                && b.span_start == a.span_start
                && b.span_end == a.span_end
        }) {
            let Some(sum) = old.milliseconds.checked_add(a.milliseconds) else {
                return false;
            };
            if sum > MAX_MS {
                return false;
            }
            old.milliseconds = sum;
        } else if simulated.len() < 16 {
            simulated.push(a.clone());
        } else {
            return false;
        }
    }
    true
}
fn merge_activity(target: &mut Vec<Activity>, more: Vec<Activity>) {
    for a in more {
        if let Some(old) = target.iter_mut().find(|b| {
            b.date == a.date
                && b.zone == a.zone
                && b.typed_pair == a.typed_pair
                && b.span_start == a.span_start
                && b.span_end == a.span_end
        }) {
            old.milliseconds = old.milliseconds.saturating_add(a.milliseconds);
        } else {
            target.push(a);
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct Totals {
    pub input: Counts,
    pub typed: Counts,
    pub pasted: Counts,
    pub replay: Counts,
    pub active_ms: u64,
    pub typed_pair_ms: u64,
    pub unassigned_ms: u64,
    pub revision_operations: u64,
    pub entries: u64,
}
impl Totals {
    pub fn collect<'a>(
        entries: impl Iterator<Item = &'a Entry>,
        from: &str,
        to: &str,
        role: Role,
    ) -> Self {
        let mut t = Self::default();
        for e in entries {
            if e.source.role != role {
                continue;
            }
            if e.date.as_str() >= from && e.date.as_str() <= to {
                t.entries += 1;
                match e.origin {
                    Origin::Undo | Origin::Redo | Origin::Restore => t.replay.plus(e.counts),
                    Origin::Programmatic => {}
                    _ => t.input.plus(e.counts),
                }
                if e.origin == Origin::Typing {
                    t.typed.plus(e.counts);
                }
                if e.origin == Origin::Paste {
                    t.pasted.plus(e.counts);
                }
                if e.mode == Mode::Revision
                    && !matches!(
                        e.origin,
                        Origin::Undo | Origin::Redo | Origin::Restore | Origin::Programmatic
                    )
                {
                    t.revision_operations =
                        t.revision_operations.saturating_add(e.counts.operations);
                }
            }
            for a in &e.activity {
                match &a.date {
                    Some(d) if d.as_str() >= from && d.as_str() <= to => {
                        t.active_ms = t.active_ms.saturating_add(a.milliseconds);
                        if a.typed_pair {
                            t.typed_pair_ms = t.typed_pair_ms.saturating_add(a.milliseconds);
                        }
                    }
                    None if a.span_start.as_str() <= to && a.span_end.as_str() >= from => {
                        t.unassigned_ms = t.unassigned_ms.saturating_add(a.milliseconds)
                    }
                    _ => {}
                }
            }
        }
        t
    }
    pub fn net(&self, footnotes: bool) -> i128 {
        self.input.net(footnotes) + self.replay.net(footnotes)
    }
}

#[cfg(test)]
mod tests {
    thread_local! {
        static MAINTENANCE_HOOK: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
            const { std::cell::RefCell::new(None) };
    }
    thread_local! {
        static OUTSIDE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    /// Counts parts read to check operation IDs outside a fold.
    pub(super) fn outside_part_read() {
        OUTSIDE_READS.with(|c| c.set(c.get() + 1));
    }
    type ArchiveHook = Box<dyn FnMut(&Path, Option<&str>)>;
    thread_local! {
        static ARCHIVE_HOOK: std::cell::RefCell<Option<ArchiveHook>> =
            const { std::cell::RefCell::new(None) };
    }
    /// Called by a fold before it archives each original, and once after all.
    pub(super) fn before_archiving(day: &Path, name: Option<&str>) {
        ARCHIVE_HOOK.with(|h| {
            if let Some(f) = h.borrow_mut().as_mut() {
                f(day, name);
            }
        });
    }
    /// Called by `flush` right after its non-blocking attempt at maintenance.
    pub(super) fn maintenance_attempted() {
        MAINTENANCE_HOOK.with(|h| {
            if let Some(f) = h.borrow_mut().as_mut() {
                f();
            }
        });
    }
    fn on_maintenance_attempt(f: impl FnMut() + 'static) {
        MAINTENANCE_HOOK.with(|h| *h.borrow_mut() = Some(Box::new(f)));
    }
    fn clear_maintenance_hook() {
        MAINTENANCE_HOOK.with(|h| *h.borrow_mut() = None);
    }
    use super::*;
    fn time(mono: u64, utc: &str, zone: &str) -> Moment {
        let z: Tz = zone.parse().unwrap();
        let at = DateTime::parse_from_rfc3339(utc)
            .unwrap()
            .with_timezone(&z)
            .fixed_offset();
        Moment {
            mono_ms: mono,
            wall: at,
            zone: Some(zone.into()),
        }
    }
    fn source() -> Source {
        Source {
            path: "manuscript/scene.md".into(),
            role: Role::Manuscript,
        }
    }
    fn count() -> Mutation {
        Mutation {
            origin: Origin::Typing,
            counts: Counts {
                added: 1,
                inserted_chars: 4,
                operations: 1,
                ..Counts::default()
            },
        }
    }
    fn root(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("wd-ledger-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(p.join("manuscript")).unwrap();
        p
    }
    #[cfg(unix)]
    #[test]
    fn a_ledger_lock_is_gone_at_once_though_a_starting_program_has_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let take = || DirLock::acquire(dir.path(), true, false).unwrap();
        let first = take().unwrap();
        assert!(take().is_none());
        let inherited = first._file.as_ref().unwrap().try_clone().unwrap();
        drop(first);
        assert!(take().is_some());
        drop(inherited);
    }

    #[test]
    fn only_observed_edit_pairs_get_time_no_startup_or_idle_tail() {
        let mut c = ActiveClock::default();
        let a = time(0, "2026-10-25T00:00:00Z", "UTC");
        let b = time(500, "2026-10-25T00:00:00.500Z", "UTC");
        assert!(
            c.edit(a, &source(), Mode::Drafting, Origin::Typing, 60_000)
                .is_empty()
        );
        assert_eq!(
            c.edit(b, &source(), Mode::Drafting, Origin::Typing, 60_000)[0].milliseconds,
            500
        );
        c.pause();
        assert!(
            c.edit(
                time(2000, "2026-10-25T00:00:02Z", "UTC"),
                &source(),
                Mode::Drafting,
                Origin::Typing,
                60_000
            )
            .is_empty()
        );
    }
    #[test]
    fn idle_document_mode_and_clock_resets_are_not_invented_time() {
        for scenario in 0..4 {
            let mut c = ActiveClock::default();
            c.edit(
                time(100, "2026-10-25T00:00:00Z", "UTC"),
                &source(),
                Mode::Drafting,
                Origin::Typing,
                1000,
            );
            let mut s = source();
            let mut mode = Mode::Drafting;
            let mono = match scenario {
                0 => 5000,
                1 => 99,
                _ => 200,
            };
            if scenario == 2 {
                s.path = "notes/other.md".into();
                s.role = Role::Notes;
            }
            if scenario == 3 {
                mode = Mode::Revision;
            }
            assert!(
                c.edit(
                    time(mono, "2026-10-25T00:00:00.100Z", "UTC"),
                    &s,
                    mode,
                    Origin::Typing,
                    1000
                )
                .is_empty()
            );
        }
    }
    #[test]
    fn civil_midnight_splits_monotonic_time_exactly() {
        let mut c = ActiveClock::default();
        c.edit(
            time(0, "2026-10-25T06:59:59Z", "America/Los_Angeles"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        let a = c.edit(
            time(2000, "2026-10-25T07:00:01Z", "America/Los_Angeles"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        assert_eq!(
            a.iter()
                .map(|a| (a.date.as_deref(), a.milliseconds))
                .collect::<Vec<_>>(),
            vec![(Some("2026-10-24"), 1000), (Some("2026-10-25"), 1000)]
        );
    }
    #[test]
    fn dst_fall_back_and_spring_forward_are_not_wall_duration() {
        for (a, b) in [
            ("2026-11-01T08:59:59Z", "2026-11-01T09:00:01Z"),
            ("2026-03-08T09:59:59Z", "2026-03-08T10:00:01Z"),
        ] {
            let mut c = ActiveClock::default();
            c.edit(
                time(0, a, "America/Los_Angeles"),
                &source(),
                Mode::Drafting,
                Origin::Typing,
                60_000,
            );
            let x = c.edit(
                time(2000, b, "America/Los_Angeles"),
                &source(),
                Mode::Drafting,
                Origin::Typing,
                60_000,
            );
            assert_eq!(x.len(), 1);
            assert_eq!(x[0].milliseconds, 2000);
            assert!(x[0].date.is_some());
        }
    }
    #[test]
    fn wall_jumps_and_zone_travel_keep_unassigned_duration_not_false_days() {
        let mut c = ActiveClock::default();
        c.edit(
            time(0, "2026-10-25T00:00:00Z", "UTC"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        let x = c.edit(
            time(500, "2026-10-24T23:00:00Z", "UTC"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        assert_eq!(x[0].date, None);
        assert_eq!(x[0].milliseconds, 500);
        let x = c.edit(
            time(1000, "2026-10-24T23:00:00.500Z", "Asia/Tokyo"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        assert_eq!(x[0].date, None);
    }
    #[test]
    fn paste_and_history_do_not_manufacture_exclusive_keyboard_time() {
        let mut c = ActiveClock::default();
        c.edit(
            time(0, "2026-10-25T00:00:00Z", "UTC"),
            &source(),
            Mode::Drafting,
            Origin::Typing,
            60_000,
        );
        let a = c.edit(
            time(500, "2026-10-25T00:00:00.500Z", "UTC"),
            &source(),
            Mode::Drafting,
            Origin::Paste,
            60_000,
        );
        assert!(!a[0].typed_pair);
        assert!(
            c.edit(
                time(1000, "2026-10-25T00:00:01Z", "UTC"),
                &source(),
                Mode::Drafting,
                Origin::Restore,
                60_000
            )
            .is_empty()
        );
    }
    #[test]
    fn ledger_writes_metadata_only_and_reopens_without_duplicating() {
        let r = root("roundtrip");
        let mut l = Ledger::load(&r);
        assert!(!r.join(".grimoire").exists());
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        assert_eq!(l.pending_count(), 1);
        assert_eq!(l.flush().unwrap(), 1);
        assert_eq!(l.flush().unwrap(), 0);
        let reopened = Ledger::load(&r);
        assert!(reopened.complete);
        assert_eq!(reopened.known, l.known);
        assert_eq!(
            Totals::collect(
                reopened.known.iter(),
                "2026-10-25",
                "2026-10-25",
                Role::Manuscript
            )
            .input
            .added,
            1
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn aggregates_are_sealed_on_failure_and_repaired_retry_keeps_both() {
        let r = root("failure");
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        l.flush().unwrap();
        let file = fs::read_dir(r.join(".grimoire/writingdeck/ledger/2026-10-25"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let saved = fs::read(&file).unwrap();
        let future = b"{\"version\":999,\"preserve\":true}";
        fs::write(&file, future).unwrap();
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        assert!(l.flush().is_err());
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        assert_eq!(l.pending_count(), 2);
        assert_eq!(fs::read(&file).unwrap(), future);
        l.reload();
        assert!(!l.complete);
        fs::write(&file, &saved).unwrap();
        l.reload();
        l.flush().unwrap();
        assert_eq!(l.known.len(), 3);
        assert_eq!(Ledger::load(&r).known.len(), 3);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn non_manuscript_replay_and_typing_are_separate() {
        let r = root("roles");
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        let s = Source {
            path: "notes/a.md".into(),
            role: Role::Notes,
        };
        l.observe(&t, s, Mode::Drafting, count(), vec![]).unwrap();
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        l.observe(
            &t,
            source(),
            Mode::Drafting,
            Mutation {
                origin: Origin::Undo,
                counts: count().counts.inverse(),
            },
            vec![],
        )
        .unwrap();
        l.flush().unwrap();
        let totals = Totals::collect(l.known.iter(), "2026-10-25", "2026-10-25", Role::Manuscript);
        assert_eq!(totals.input.added, 1);
        assert_eq!(totals.replay.removed, 1);
        assert_eq!(totals.net(false), 0);
        assert_eq!(totals.typed.added, 1);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn pending_groups_stay_in_memory_until_a_successful_guarded_write() {
        let r = root("pending");
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        for _ in 0..1000 {
            l.observe(&t, source(), Mode::Drafting, count(), vec![])
                .unwrap();
        }
        assert!(l.known.is_empty());
        assert_eq!(l.pending_count(), 1);
        l.flush().unwrap();
        assert_eq!(l.known[0].counts.added, 1000);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn separate_sessions_do_not_share_writers_or_overwrite() {
        let r = root("sessions");
        let mut a = Ledger::load(&r);
        let mut b = Ledger::load(&r);
        assert_ne!(a.session, b.session);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        for l in [&mut a, &mut b] {
            l.observe(&t, source(), Mode::Drafting, count(), vec![])
                .unwrap();
            l.flush().unwrap();
        }
        let l = Ledger::load(&r);
        assert!(l.complete);
        assert_eq!(l.known.len(), 2);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn part_rotation_keeps_all_unique_records() {
        let r = root("rotate");
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-25T00:00:00Z", "UTC");
        for _ in 0..130 {
            l.observe(&t, source(), Mode::Drafting, count(), vec![])
                .unwrap();
            l.flush().unwrap();
        }
        assert_eq!(Ledger::load(&r).known.len(), 130);
        assert_eq!(
            fs::read_dir(r.join(".grimoire/writingdeck/ledger/2026-10-25"))
                .unwrap()
                .count(),
            2
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn batched_multipart_failure_retains_the_unpublished_prefix_and_exact_retry_has_no_duplicates()
    {
        let root = std::env::temp_dir().join(format!("wd-batch-ledger-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir(&root).unwrap();
        let mut ledger = Ledger::load(&root);
        let at = Moment {
            mono_ms: 0,
            wall: DateTime::parse_from_rfc3339("2026-10-25T12:00:00+00:00").unwrap(),
            zone: Some("UTC".into()),
        };
        for i in 0..260 {
            ledger
                .observe(
                    &at,
                    Source {
                        path: format!("manuscript/scene-{i}.md").into(),
                        role: Role::Manuscript,
                    },
                    Mode::Drafting,
                    Mutation {
                        origin: Origin::Typing,
                        counts: Counts {
                            added: 1,
                            inserted_chars: 4,
                            operations: 1,
                            ..Counts::default()
                        },
                    },
                    vec![],
                )
                .unwrap();
        }
        let blocked = root.join(format!(
            ".grimoire/writingdeck/ledger/2026-10-25/{}-000002.json",
            ledger.session
        ));
        fs::create_dir_all(blocked.parent().unwrap()).unwrap();
        let future = b"{\"version\":999,\"keep\":true}";
        fs::write(&blocked, future).unwrap();
        assert!(ledger.flush().is_err());
        assert_eq!(ledger.known.len(), 128);
        assert_eq!(ledger.pending_count(), 132);
        assert_eq!(fs::read(&blocked).unwrap(), future);
        fs::remove_file(blocked).unwrap();
        assert_eq!(ledger.flush().unwrap(), 132);
        assert_eq!(ledger.pending_count(), 0);
        let loaded = Ledger::load(&root);
        assert!(loaded.complete);
        assert_eq!(loaded.known.len(), 260);
        assert_eq!(ledger.flush().unwrap(), 0);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn long_reference_activity_groups_roll_parts_by_bytes_before_the_record_limit() {
        let root = std::env::temp_dir().join(format!("wd-byte-ledger-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("manuscript")).unwrap();
        let mut ledger = Ledger::load(&root);
        let at = Moment {
            mono_ms: 0,
            wall: DateTime::parse_from_rfc3339("2026-10-25T12:00:00+00:00").unwrap(),
            zone: Some("UTC".into()),
        };
        let activity = Activity {
            date: Some("2026-10-25".into()),
            zone: Some("UTC".into()),
            span_start: "2026-10-25".into(),
            span_end: "2026-10-25".into(),
            milliseconds: 1,
            typed_pair: false,
        };
        for i in 0..128 {
            ledger
                .observe(
                    &at,
                    Source {
                        path: format!("manuscript/{}-{i}.md", "語".repeat(3000)).into(),
                        role: Role::Manuscript,
                    },
                    Mode::Drafting,
                    Mutation {
                        origin: Origin::Typing,
                        counts: Counts {
                            added: 1,
                            inserted_chars: 4,
                            operations: 1,
                            ..Counts::default()
                        },
                    },
                    vec![activity.clone(); 16],
                )
                .unwrap();
        }
        assert_eq!(ledger.flush().unwrap(), 128);
        let entries: Vec<_> = fs::read_dir(root.join(".grimoire/writingdeck/ledger/2026-10-25"))
            .unwrap()
            .map(|p| p.unwrap())
            .collect();
        assert!(entries.len() > 1);
        assert!(
            entries
                .iter()
                .all(|p| p.metadata().unwrap().len() <= statefile::MAX_BYTES as u64)
        );
        let loaded = Ledger::load(&root);
        assert!(loaded.complete);
        assert_eq!(loaded.known.len(), 128);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn nrisk_143_002_archive_dir_is_ignored_by_read_all() {
        let r = root("archive-ignored");
        let archive = r.join(".grimoire/writingdeck/ledger/archive/2026-10-20");
        fs::create_dir_all(&archive).unwrap();
        let l = Ledger::load(&r);
        assert!(
            l.complete,
            "expected archive dir to be ignored: {}",
            l.warning
        );
        fs::remove_dir_all(r).unwrap();
    }
    fn totals_eq(a: &Totals, b: &Totals) -> bool {
        a.input == b.input
            && a.typed == b.typed
            && a.pasted == b.pasted
            && a.replay == b.replay
            && a.active_ms == b.active_ms
            && a.typed_pair_ms == b.typed_pair_ms
            && a.unassigned_ms == b.unassigned_ms
            && a.revision_operations == b.revision_operations
            && a.net(false) == b.net(false)
            && a.net(true) == b.net(true)
    }
    fn write_part_file(root: &Path, day: &str, session: &str, part_no: u32, entries: Vec<Entry>) {
        let dir = root.join(format!(".grimoire/writingdeck/ledger/{day}"));
        fs::create_dir_all(&dir).unwrap();
        let part = Part {
            version: 1,
            session: session.to_owned(),
            part: part_no,
            entries,
        };
        part.validate().unwrap();
        let bytes = serde_json::to_vec_pretty(&part).unwrap();
        fs::write(dir.join(format!("{session}-{part_no:06}.json")), bytes).unwrap();
    }
    #[test]
    fn nrisk_143_002_fold_preserves_totals_and_archives_originals() {
        let r = root("fold-totals");
        let act = |ms| Activity {
            date: Some("2026-10-20".into()),
            zone: Some("UTC".into()),
            span_start: "2026-10-20".into(),
            span_end: "2026-10-20".into(),
            milliseconds: ms,
            typed_pair: true,
        };
        for i in 1..=3u32 {
            let session = format!("s{i}");
            let entry = Entry {
                id: format!("{session}-1"),
                date: "2026-10-20".into(),
                zone: Some("UTC".into()),
                first_at: format!("2026-10-20T1{i}:00:00+00:00"),
                last_at: format!("2026-10-20T1{i}:05:00+00:00"),
                source: source(),
                mode: if i == 3 {
                    Mode::Revision
                } else {
                    Mode::Drafting
                },
                origin: if i == 2 {
                    Origin::Paste
                } else {
                    Origin::Typing
                },
                counts: Counts {
                    added: i as u64,
                    foot_added: 1,
                    inserted_chars: 10,
                    operations: 2,
                    ..Counts::default()
                },
                activity: vec![act(1000 * i as u64)],
            };
            write_part_file(&r, "2026-10-20", &session, 1, vec![entry]);
        }
        // Today's part must remain unfolded.
        let today_entry = Entry {
            id: "stoday-1".into(),
            date: "2026-10-25".into(),
            zone: Some("UTC".into()),
            first_at: "2026-10-25T09:00:00+00:00".into(),
            last_at: "2026-10-25T09:01:00+00:00".into(),
            source: source(),
            mode: Mode::Drafting,
            origin: Origin::Typing,
            counts: Counts {
                added: 7,
                operations: 1,
                ..Counts::default()
            },
            activity: vec![],
        };
        write_part_file(&r, "2026-10-25", "stoday", 1, vec![today_entry]);

        let before = Ledger::load(&r);
        assert!(before.complete);
        let t_past_before = Totals::collect(
            before.known.iter(),
            "2026-10-20",
            "2026-10-20",
            Role::Manuscript,
        );
        let t_all_before = Totals::collect(
            before.known.iter(),
            "2026-10-01",
            "2026-10-31",
            Role::Manuscript,
        );

        let mut ledger = Ledger::load(&r);
        assert!(ledger.fold_old_parts("2026-10-25").unwrap());
        ledger.reload();
        assert!(ledger.complete, "{}", ledger.warning);

        let t_past_after = Totals::collect(
            ledger.known.iter(),
            "2026-10-20",
            "2026-10-20",
            Role::Manuscript,
        );
        let t_all_after = Totals::collect(
            ledger.known.iter(),
            "2026-10-01",
            "2026-10-31",
            Role::Manuscript,
        );
        assert!(totals_eq(&t_past_before, &t_past_after));
        assert!(totals_eq(&t_all_before, &t_all_after));

        // Originals preserved in archive/; active dir reduced to 1 folded part.
        assert_eq!(
            fs::read_dir(r.join(".grimoire/writingdeck/ledger-archive/2026-10-20"))
                .unwrap()
                .count(),
            3
        );
        assert_eq!(
            fs::read_dir(r.join(".grimoire/writingdeck/ledger/2026-10-20"))
                .unwrap()
                .filter(|e| e
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .and_then(|s| s.to_str())
                    == Some("json"))
                .count(),
            1
        );
        // Today's directory is untouched.
        assert!(
            r.join(".grimoire/writingdeck/ledger/2026-10-25/stoday-000001.json")
                .exists()
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn nrisk_143_002_fold_keeps_ledger_loadable_past_16384_parts() {
        let r = root("fold-many-parts");
        let day = "2026-10-10";
        // Populate 1,030 part files (just over FOLD_FILES = 1,024) and confirm
        // reload automatically folds them to 1 part while keeping exact totals.
        for i in 1..=1030u32 {
            let session = format!("sp{i}");
            let entry = Entry {
                id: format!("{session}-1"),
                date: day.into(),
                zone: Some("UTC".into()),
                first_at: "2026-10-10T10:00:00+00:00".into(),
                last_at: "2026-10-10T10:00:01+00:00".into(),
                source: source(),
                mode: Mode::Drafting,
                origin: Origin::Typing,
                counts: Counts {
                    added: 1,
                    inserted_chars: 4,
                    operations: 1,
                    ..Counts::default()
                },
                activity: vec![],
            };
            write_part_file(&r, day, &session, 1, vec![entry]);
        }
        let loaded = Ledger::load(&r);
        assert!(loaded.complete, "{}", loaded.warning);
        let t = Totals::collect(loaded.known.iter(), day, day, Role::Manuscript);
        assert_eq!(t.input.added, 1030);
        assert_eq!(
            fs::read_dir(r.join(format!(".grimoire/writingdeck/ledger/{day}")))
                .unwrap()
                .filter(|e| e
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .and_then(|s| s.to_str())
                    == Some("json"))
                .count(),
            1
        );
        assert_eq!(
            fs::read_dir(r.join(format!(".grimoire/writingdeck/ledger-archive/{day}")))
                .unwrap()
                .count(),
            1030
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn nrisk_143_002_fold_crash_safety_at_every_step() {
        let r = root("fold-crash");
        let day = "2026-10-20";
        let day_path = r.join(format!(".grimoire/writingdeck/ledger/{day}"));
        let archive_day = r.join(format!(".grimoire/writingdeck/ledger-archive/{day}"));
        for i in 1..=3u32 {
            let session = format!("sc{i}");
            let entry = Entry {
                id: format!("{session}-1"),
                date: day.into(),
                zone: Some("UTC".into()),
                first_at: "2026-10-20T10:00:00+00:00".into(),
                last_at: "2026-10-20T10:01:00+00:00".into(),
                source: source(),
                mode: Mode::Drafting,
                origin: Origin::Typing,
                counts: Counts {
                    added: 10,
                    inserted_chars: 40,
                    operations: 1,
                    ..Counts::default()
                },
                activity: vec![],
            };
            write_part_file(&r, day, &session, 1, vec![entry]);
        }
        let originals = vec![
            "sc1-000001.json".to_owned(),
            "sc2-000001.json".to_owned(),
            "sc3-000001.json".to_owned(),
        ];
        let folded_name = "ffold-000001.json".to_owned();
        let folded_part = Part {
            version: 1,
            session: "ffold".into(),
            part: 1,
            entries: vec![Entry {
                id: "ffold-1".into(),
                date: day.into(),
                zone: Some("UTC".into()),
                first_at: "2026-10-20T10:00:00+00:00".into(),
                last_at: "2026-10-20T10:01:00+00:00".into(),
                source: source(),
                mode: Mode::Drafting,
                origin: Origin::Typing,
                counts: Counts {
                    added: 30,
                    inserted_chars: 120,
                    operations: 3,
                    ..Counts::default()
                },
                activity: vec![],
            }],
        };
        let folded_bytes = serde_json::to_vec_pretty(&folded_part).unwrap();
        let journal = FoldJournal {
            originals: originals.clone(),
            folded: vec![folded_name.clone()],
        };
        let journal_bytes = serde_json::to_vec_pretty(&journal).unwrap();

        // Case 1: Crash after writing staging + journal, before moving ANY original.
        fs::write(
            day_path.join(format!("{folded_name}.{FOLD_STAGING_EXT}")),
            &folded_bytes,
        )
        .unwrap();
        fs::write(day_path.join(FOLD_JOURNAL), &journal_bytes).unwrap();
        let l1 = Ledger::load(&r);
        assert!(l1.complete, "{}", l1.warning);
        assert_eq!(
            Totals::collect(l1.known.iter(), day, day, Role::Manuscript)
                .input
                .added,
            30
        );

        // Case 2: Crash mid-move (1 of 3 originals moved to archive, staging not yet renamed).
        fs::create_dir_all(&archive_day).unwrap();
        fs::write(
            day_path.join(format!("{folded_name}.{FOLD_STAGING_EXT}")),
            &folded_bytes,
        )
        .unwrap();
        fs::write(day_path.join(FOLD_JOURNAL), &journal_bytes).unwrap();
        fs::rename(
            day_path.join(&originals[0]),
            archive_day.join(&originals[0]),
        )
        .unwrap();
        let l2 = Ledger::load(&r);
        assert!(l2.complete, "{}", l2.warning);
        assert_eq!(
            Totals::collect(l2.known.iter(), day, day, Role::Manuscript)
                .input
                .added,
            30
        );
        // Recovery should have finished moving all originals and committed the folded part.
        assert!(!day_path.join(FOLD_JOURNAL).exists());
        assert!(day_path.join(&folded_name).exists());
        assert_eq!(fs::read_dir(&archive_day).unwrap().count(), 3);

        fs::remove_dir_all(r).unwrap();
    }
    /// Simulate rc35's `Ledger::read_all` loop verbatim from commit 6dc780ef.
    fn rc35_read_all(project_root: &Path) -> Result<Vec<Entry>> {
        let probe = statefile::checked(
            project_root,
            Path::new(".grimoire/writingdeck/ledger/probe.json"),
        )?;
        let root = probe.parent().context("missing ledger directory")?;
        if !root.exists() {
            return Ok(vec![]);
        }
        let mut out = Vec::new();
        let mut ids = BTreeSet::new();
        let mut files = 0;
        let mut total_bytes = 0;
        for (day_count, day) in fs::read_dir(root)?.enumerate() {
            if day_count >= 16384 {
                bail!("ledger date directory bound exceeded; history unavailable, not zero");
            }
            let day = day?;
            let name = day.file_name().to_string_lossy().to_string();
            if crate::journal::date(&name).is_err() {
                if day.file_type()?.is_dir()
                    || day.file_type()?.is_symlink()
                    || day.path().extension().is_some_and(|e| e == "json")
                {
                    bail!(
                        "unrecognized ledger entry; originals preserved; no complete total assumed"
                    );
                }
                continue;
            }
            if day.file_type()?.is_symlink() || !day.file_type()?.is_dir() {
                bail!("invalid ledger date directory");
            }
            for file in fs::read_dir(day.path())? {
                let file = file?;
                files += 1;
                if files > 16384 {
                    bail!(
                        "ledger history exceeds bounded scan; narrow/archive with originals retained"
                    );
                }
                if file.path().extension().and_then(|e| e.to_str()) != Some("json") {
                    continue;
                }
                let relative = file.path().strip_prefix(project_root)?.to_path_buf();
                let bytes =
                    statefile::read(project_root, &relative)?.context("ledger part disappeared")?;
                total_bytes += bytes.len();
                if total_bytes > 64 * 1024 * 1024 {
                    bail!("ledger history exceeds 64 MiB scan");
                }
                let part: Part = serde_json::from_slice(&bytes)?;
                part.validate()?;
                let expected = format!("{}-{:06}.json", part.session, part.part);
                if file.file_name().to_string_lossy() != expected {
                    bail!("ledger filename/receipt mismatch");
                }
                for entry in part.entries {
                    if entry.date != name || !ids.insert(entry.id.clone()) {
                        bail!("ledger dates or IDs conflict; no total guessed");
                    }
                    out.push(entry);
                }
            }
        }
        Ok(out)
    }
    #[test]
    fn nrisk_143_002_rc35_reads_folded_ledger_with_same_totals() {
        let r = root("rc35-compat");
        let day = "2026-10-20";
        for i in 1..=3u32 {
            let session = format!("sr{i}");
            let entry = Entry {
                id: format!("{session}-1"),
                date: day.into(),
                zone: Some("UTC".into()),
                first_at: format!("2026-10-20T1{i}:00:00+00:00"),
                last_at: format!("2026-10-20T1{i}:05:00+00:00"),
                source: source(),
                mode: Mode::Drafting,
                origin: Origin::Typing,
                counts: Counts {
                    added: i as u64,
                    inserted_chars: 10,
                    operations: 2,
                    ..Counts::default()
                },
                activity: vec![],
            };
            write_part_file(&r, day, &session, 1, vec![entry]);
        }
        let before = rc35_read_all(&r).unwrap();
        let t_before = Totals::collect(before.iter(), day, day, Role::Manuscript);

        let mut ledger = Ledger::load(&r);
        assert!(ledger.fold_old_parts("2026-10-25").unwrap());

        let after_rc35 = rc35_read_all(&r)
            .expect("rc35 must still be able to read a folded ledger without error");
        let t_after = Totals::collect(after_rc35.iter(), day, day, Role::Manuscript);
        assert!(totals_eq(&t_before, &t_after));
        assert!(
            !r.join(".grimoire/writingdeck/ledger/archive").exists(),
            "folding must not create an archive directory inside ledger/"
        );
        assert_eq!(
            fs::read_dir(r.join(".grimoire/writingdeck/ledger-archive/2026-10-20"))
                .unwrap()
                .count(),
            3
        );
        fs::remove_dir_all(r).unwrap();
    }
    fn r148_entry(session: &str, day: &str, added: u64) -> Entry {
        Entry {
            id: format!("{session}-1"),
            date: day.into(),
            zone: Some("UTC".into()),
            first_at: format!("{day}T10:00:00+00:00"),
            last_at: format!("{day}T10:01:00+00:00"),
            source: source(),
            mode: Mode::Drafting,
            origin: Origin::Typing,
            counts: Counts {
                added,
                inserted_chars: 4 * added,
                operations: 1,
                ..Counts::default()
            },
            activity: vec![],
        }
    }
    fn r148_added(entries: &[Entry], day: &str) -> u64 {
        Totals::collect(entries.iter(), day, day, Role::Manuscript)
            .input
            .added
    }
    fn r148_tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(root: &Path, at: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for e in fs::read_dir(at).unwrap() {
                let e = e.unwrap();
                let p = e.path();
                if e.file_type().unwrap().is_dir() {
                    walk(root, &p, out);
                } else {
                    out.insert(
                        p.strip_prefix(root).unwrap().to_path_buf(),
                        fs::read(&p).unwrap_or_default(),
                    );
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(root, root, &mut out);
        out
    }
    /// The three-original crash fixture: staged replacement plus a complete marker.
    fn r148_crash_fixture(r: &Path, day: &str) -> (PathBuf, Vec<String>, String) {
        let day_path = r.join(format!(".grimoire/writingdeck/ledger/{day}"));
        for i in 1..=3u32 {
            let session = format!("sc{i}");
            write_part_file(r, day, &session, 1, vec![r148_entry(&session, day, 10)]);
        }
        let originals: Vec<String> = (1..=3).map(|i| format!("sc{i}-000001.json")).collect();
        let folded = "ffold-000001.json".to_owned();
        let mut entry = r148_entry("ffold", day, 30);
        entry.counts.operations = 3;
        let part = Part {
            version: 1,
            session: "ffold".into(),
            part: 1,
            entries: vec![entry],
        };
        fs::write(
            day_path.join(format!("{folded}.{FOLD_STAGING_EXT}")),
            serde_json::to_vec_pretty(&part).unwrap(),
        )
        .unwrap();
        let journal = FoldJournal {
            originals: originals.clone(),
            folded: vec![folded.clone()],
        };
        fs::write(
            day_path.join(FOLD_JOURNAL),
            serde_json::to_vec_pretty(&journal).unwrap(),
        )
        .unwrap();
        (day_path, originals, folded)
    }
    #[test]
    fn r148_check_config_audit_never_folds_or_recovers() {
        let r = root("r148-inspect");
        let day = "2026-10-10";
        for i in 1..=1030u32 {
            let session = format!("si{i}");
            write_part_file(&r, day, &session, 1, vec![r148_entry(&session, day, 1)]);
        }
        let before = r148_tree(&r);
        let audit = Ledger::inspect(&r);
        assert!(audit.complete, "{}", audit.warning);
        assert_eq!(r148_added(&audit.known, day), 1030);
        assert_eq!(r148_tree(&r), before, "an audit must not change any file");
        assert!(!r.join(".grimoire/writingdeck/ledger-archive").exists());
        // An interrupted fold is read in place and left for the app to finish.
        let other = "2026-10-20";
        let (day_path, originals, _) = r148_crash_fixture(&r, other);
        fs::create_dir_all(r.join(format!(".grimoire/writingdeck/ledger-archive/{other}")))
            .unwrap();
        fs::rename(
            day_path.join(&originals[0]),
            r.join(format!(
                ".grimoire/writingdeck/ledger-archive/{other}/{}",
                originals[0]
            )),
        )
        .unwrap();
        let before = r148_tree(&r);
        let audit = Ledger::inspect(&r);
        assert!(audit.complete, "{}", audit.warning);
        assert_eq!(r148_added(&audit.known, other), 30);
        assert_eq!(r148_tree(&r), before, "an audit must not recover a fold");
        let mut audit = audit;
        assert!(audit.fold_old_parts("2026-10-25").is_err());
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r148_marker_interrupted_before_publication_keeps_originals_readable() {
        let r = root("r148-unpublished");
        let day = "2026-10-20";
        let (day_path, originals, folded) = r148_crash_fixture(&r, day);
        // Stopped while writing the marker: originals intact, marker incomplete.
        fs::write(day_path.join(FOLD_JOURNAL), br#"{"originals":["sc1-0000"#).unwrap();
        let first = Ledger::load(&r);
        assert!(first.complete, "{}", first.warning);
        assert_eq!(r148_added(&first.known, day), 30);
        let again = Ledger::load(&r);
        assert!(again.complete, "{}", again.warning);
        assert_eq!(r148_added(&again.known, day), 30);
        for name in &originals {
            assert!(day_path.join(name).exists());
        }
        assert!(!day_path.join(FOLD_JOURNAL).exists());
        assert!(
            !day_path
                .join(format!("{folded}.{FOLD_STAGING_EXT}"))
                .exists()
        );
        // An empty marker is the same pre-transfer state, and the audit reads it too.
        fs::remove_dir_all(&r).unwrap();
        let r = root("r148-unpublished-empty");
        let (day_path, _, _) = r148_crash_fixture(&r, day);
        fs::write(day_path.join(FOLD_JOURNAL), b"").unwrap();
        let before = r148_tree(&r);
        let audit = Ledger::inspect(&r);
        assert!(audit.complete, "{}", audit.warning);
        assert_eq!(r148_added(&audit.known, day), 30);
        assert_eq!(r148_tree(&r), before);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r148_unpublished_fold_leftovers_are_cleared_before_folding() {
        let r = root("r148-publish");
        let day = "2026-10-20";
        for i in 1..=3u32 {
            let session = format!("sp{i}");
            write_part_file(&r, day, &session, 1, vec![r148_entry(&session, day, 2)]);
        }
        let day_path = r.join(format!(".grimoire/writingdeck/ledger/{day}"));
        // A leftover draft from an earlier unpublished fold is removed, never published.
        fs::write(day_path.join(FOLD_JOURNAL_TMP), b"{\"originals\":").unwrap();
        fs::write(day_path.join("fstale-000001.json.fold"), b"{}").unwrap();
        let mut l = Ledger::load(&r);
        assert!(l.fold_old_parts("2026-10-25").unwrap());
        assert!(!day_path.join(FOLD_JOURNAL_TMP).exists());
        assert!(!day_path.join(FOLD_JOURNAL).exists());
        assert!(!day_path.join("fstale-000001.json.fold").exists());
        l.reload();
        assert!(l.complete, "{}", l.warning);
        assert_eq!(r148_added(&l.known, day), 6);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r148_a_live_fold_is_not_recovered_by_a_second_loader() {
        let r = root("r148-live");
        let day = "2026-10-20";
        // A ledger opened before the fold existed, so opening it recovered nothing.
        let mut second = Ledger::load(&r);
        let (day_path, originals, folded) = r148_crash_fixture(&r, day);
        let ledger = r.join(".grimoire/writingdeck/ledger");
        // Another process owns maintenance and is between publishing its marker
        // and moving originals. It holds the lock until told to let go.
        let (held, wait) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let owner = std::thread::spawn(move || {
            let lock = DirLock::acquire(&ledger, true, false).unwrap().unwrap();
            held.send(()).unwrap();
            released.recv().unwrap();
            drop(lock);
        });
        wait.recv().unwrap();
        assert!(
            !second.fold_if_needed("2026-10-25").unwrap(),
            "maintenance is deferred to the live owner"
        );
        assert!(
            day_path.join(FOLD_JOURNAL).exists(),
            "the live fold's marker must remain"
        );
        assert!(
            day_path
                .join(format!("{folded}.{FOLD_STAGING_EXT}"))
                .exists(),
            "the live fold's staged parts must remain"
        );
        for name in &originals {
            assert!(day_path.join(name).exists());
        }
        // Readers wait for the shared lock, so let the owner go first.
        release.send(()).unwrap();
        owner.join().unwrap();
        let audit = Ledger::inspect(&r);
        assert!(audit.complete, "{}", audit.warning);
        assert_eq!(r148_added(&audit.known, day), 30);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r148_recovery_keeps_the_marker_when_a_replacement_is_missing() {
        let r = root("r148-missing");
        let day = "2026-10-20";
        let (day_path, originals, folded) = r148_crash_fixture(&r, day);
        let archive_day = r.join(format!(".grimoire/writingdeck/ledger-archive/{day}"));
        fs::create_dir_all(&archive_day).unwrap();
        fs::rename(
            day_path.join(&originals[0]),
            archive_day.join(&originals[0]),
        )
        .unwrap();
        fs::remove_file(day_path.join(format!("{folded}.{FOLD_STAGING_EXT}"))).unwrap();
        let l = Ledger::load(&r);
        assert!(!l.complete, "partial totals must not be reported complete");
        assert!(day_path.join(FOLD_JOURNAL).exists());
        assert!(day_path.join(&originals[1]).exists());
        assert!(day_path.join(&originals[2]).exists());
        assert_eq!(fs::read_dir(&archive_day).unwrap().count(), 1);
        fs::remove_dir_all(r).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn r148_linked_archive_destinations_are_refused_by_fold_and_recovery() {
        use std::os::unix::fs::symlink;
        let r = root("r148-archive-link");
        let outside = root("r148-archive-link-outside");
        fs::remove_dir(outside.join("manuscript")).unwrap();
        let day = "2026-10-20";
        for i in 1..=3u32 {
            let session = format!("sl{i}");
            write_part_file(&r, day, &session, 1, vec![r148_entry(&session, day, 1)]);
        }
        symlink(&outside, r.join(".grimoire/writingdeck/ledger-archive")).unwrap();
        let mut l = Ledger::load(&r);
        assert!(l.fold_old_parts("2026-10-25").is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        fs::remove_file(r.join(".grimoire/writingdeck/ledger-archive")).unwrap();
        // A real archive directory with a linked day directory is refused too.
        fs::create_dir_all(r.join(".grimoire/writingdeck/ledger-archive")).unwrap();
        symlink(
            &outside,
            r.join(format!(".grimoire/writingdeck/ledger-archive/{day}")),
        )
        .unwrap();
        assert!(l.fold_old_parts("2026-10-25").is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        // Recovery of an interrupted fold refuses the same linked day directory.
        let other = "2026-10-21";
        let (day_path, originals, _) = r148_crash_fixture(&r, other);
        symlink(
            &outside,
            r.join(format!(".grimoire/writingdeck/ledger-archive/{other}")),
        )
        .unwrap();
        fs::rename(day_path.join(&originals[0]), outside.join("moved-by-test")).unwrap();
        let loaded = Ledger::load(&r);
        assert!(!loaded.complete);
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
        assert!(day_path.join(&originals[1]).exists());
        fs::remove_dir_all(r).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }
    #[test]
    fn r148_recovery_refuses_marker_names_outside_the_day() {
        let r = root("r148-marker-names");
        let day = "2026-10-20";
        let (day_path, _, folded) = r148_crash_fixture(&r, day);
        fs::write(r.join("outside-000001.json"), b"keep").unwrap();
        for bad in [
            "../../../../outside-000001.json",
            "sc1-000001.json/../../../../../outside-000001.json",
            "Upper-000001.json",
            "sc1-1.json",
        ] {
            let journal = FoldJournal {
                originals: vec![
                    "sc2-000001.json".into(),
                    bad.into(),
                    "missing-000001.json".into(),
                ],
                folded: vec![folded.clone()],
            };
            fs::write(
                day_path.join(FOLD_JOURNAL),
                serde_json::to_vec_pretty(&journal).unwrap(),
            )
            .unwrap();
            let l = Ledger::load(&r);
            assert!(!l.complete, "{bad} must be refused");
            assert_eq!(fs::read(r.join("outside-000001.json")).unwrap(), b"keep");
            assert!(day_path.join("sc2-000001.json").exists());
            assert!(Ledger::inspect(&r).warning.contains("marker"));
        }
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r148_fold_charges_the_byte_budget_before_reading_a_part() {
        let r = root("r148-budget");
        let day = "2026-10-20";
        for i in 1..=3u32 {
            let session = format!("sa{i}");
            write_part_file(&r, day, &session, 1, vec![r148_entry(&session, day, 1)]);
        }
        let mut l = Ledger::load(&r);
        // A part far past the scan budget sorts last; it must not be read.
        let big = r.join(format!(".grimoire/writingdeck/ledger/{day}/sz-000001.json"));
        fs::File::create(&big)
            .unwrap()
            .set_len(MAX_SCAN_BYTES as u64 + 1)
            .unwrap();
        assert!(l.fold_old_parts("2026-10-25").unwrap());
        assert_eq!(fs::metadata(&big).unwrap().len(), MAX_SCAN_BYTES as u64 + 1);
        assert_eq!(
            fs::read_dir(r.join(format!(".grimoire/writingdeck/ledger-archive/{day}")))
                .unwrap()
                .count(),
            3
        );
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r148_interrupted_fold_files_count_toward_the_scan_bound() {
        let r = root("r148-journal-bound");
        let day = "2026-10-20";
        let (day_path, _, _) = r148_crash_fixture(&r, day);
        for i in 0..MAX_SCAN_FILES {
            fs::write(day_path.join(format!("x{i}.txt")), b"").unwrap();
        }
        let audit = Ledger::inspect(&r);
        assert!(!audit.complete);
        assert!(audit.warning.contains("bounded scan"), "{}", audit.warning);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r148_merge_candidates_are_indexed_not_rescanned() {
        let day = "2026-10-20";
        let mut entries: Vec<Entry> = (0..4096u32)
            .map(|i| {
                let mut e = r148_entry(&format!("sm{i}"), day, 1);
                e.source.path = format!("manuscript/scene-{i}.md").into();
                e
            })
            .collect();
        // Two groups that share every key still merge into one.
        entries.push(r148_entry("sdup1", day, 2));
        entries.push(r148_entry("sdup2", day, 3));
        MERGE_CANDIDATES.with(|c| c.set(0));
        let merged = merge_entries(entries);
        let checks = MERGE_CANDIDATES.with(|c| c.get());
        assert!(
            checks <= 8,
            "{checks} merge comparisons for distinct sources"
        );
        assert_eq!(merged.len(), 4097);
        assert_eq!(r148_added(&merged, day), 4096 + 5);
        // Many groups of one key, each already at the operation limit: no two can
        // merge, and full groups must not be searched again for every entry.
        let full: Vec<Entry> = (0..4096u32)
            .map(|i| {
                let mut e = r148_entry(&format!("sk{i}"), day, 1);
                e.counts.operations = 1_000_000_000;
                e
            })
            .collect();
        MERGE_CANDIDATES.with(|c| c.set(0));
        let merged = merge_entries(full);
        let checks = MERGE_CANDIDATES.with(|c| c.get());
        assert!(
            checks <= 4 * 4096,
            "{checks} merge comparisons for one key with full groups"
        );
        assert_eq!(merged.len(), 4096);
        assert_eq!(r148_added(&merged, day), 4096);
    }
    #[test]
    fn r148_a_writer_continues_after_its_part_is_folded_locally() {
        let r = root("r148-writer-local");
        let day = "2026-10-20";
        let mut l = Ledger::load(&r);
        let t = time(0, "2026-10-20T10:00:00Z", "UTC");
        l.observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        l.flush().unwrap();
        for i in 1..=2u32 {
            let session = format!("so{i}");
            write_part_file(&r, day, &session, 1, vec![r148_entry(&session, day, 1)]);
        }
        assert!(l.fold_old_parts("2026-10-25").unwrap());
        // The local fold hands the writer on to the next part number itself,
        // without depending on finding its bytes in the archive later.
        assert!(!l.writers.contains_key(day));
        assert_eq!(l.next_part.get(day), Some(&2));
        l.reload();
        assert!(l.complete);
        assert!(!l.known.iter().any(|e| e.id.starts_with(&l.session)));
        assert!(
            l.session_recorded(),
            "the fold must not erase a session write"
        );
        let t = time(1, "2026-10-20T10:05:00Z", "UTC");
        l.observe(&t, source(), Mode::Revision, count(), vec![])
            .unwrap();
        l.flush().expect("the writer continues after a local fold");
        let reopened = Ledger::load(&r);
        assert!(reopened.complete, "{}", reopened.warning);
        assert_eq!(r148_added(&reopened.known, day), 4);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r148_a_writer_rotates_only_after_another_process_archived_its_part() {
        let r = root("r148-writer-external");
        let day = "2026-10-20";
        let mut writer = Ledger::load(&r);
        let t = time(0, "2026-10-20T10:00:00Z", "UTC");
        writer
            .observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        writer.flush().unwrap();
        for i in 1..=2u32 {
            let session = format!("se{i}");
            write_part_file(&r, day, &session, 1, vec![r148_entry(&session, day, 1)]);
        }
        let mut maintainer = Ledger::load(&r);
        assert!(maintainer.fold_old_parts("2026-10-25").unwrap());
        let t = time(1, "2026-10-20T10:05:00Z", "UTC");
        writer
            .observe(&t, source(), Mode::Revision, count(), vec![])
            .unwrap();
        writer
            .flush()
            .expect("the writer continues after another process's fold");
        let reopened = Ledger::load(&r);
        assert!(reopened.complete, "{}", reopened.warning);
        assert_eq!(r148_added(&reopened.known, day), 4);
        // An ordinary deletion is still a conflict, not a fold.
        let mut deleted = Ledger::load(&r);
        let t = time(2, "2026-10-21T10:00:00Z", "UTC");
        deleted
            .observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        deleted.flush().unwrap();
        fs::remove_file(r.join(format!(
            ".grimoire/writingdeck/ledger/2026-10-21/{}-000001.json",
            deleted.session
        )))
        .unwrap();
        let t = time(3, "2026-10-21T10:05:00Z", "UTC");
        deleted
            .observe(&t, source(), Mode::Revision, count(), vec![])
            .unwrap();
        assert!(deleted.flush().is_err());
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r264f2_a_writer_open_during_an_interrupted_fold_keeps_its_groups() {
        let r = root("r264f2-writer-fold");
        let day = "2026-10-20";
        let mut writer = Ledger::load(&r);
        let t = time(0, "2026-10-20T10:00:00Z", "UTC");
        writer
            .observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        writer.flush().unwrap();
        let own = format!("{}-000001.json", writer.session);
        for i in 1..=2u32 {
            let session = format!("sw{i}");
            write_part_file(&r, day, &session, 1, vec![r148_entry(&session, day, 1)]);
        }
        // A fold of all three parts stopped after archiving one of them. Its
        // replacement already counts the writer's first group; the writer's part
        // is still active.
        let day_path = r.join(format!(".grimoire/writingdeck/ledger/{day}"));
        let mut entry = r148_entry("ffold", day, 3);
        entry.counts.operations = 3;
        let part = Part {
            version: 1,
            session: "ffold".into(),
            part: 1,
            entries: vec![entry],
        };
        fs::write(
            day_path.join(format!("ffold-000001.json.{FOLD_STAGING_EXT}")),
            serde_json::to_vec_pretty(&part).unwrap(),
        )
        .unwrap();
        let journal = FoldJournal {
            originals: vec![
                "sw1-000001.json".into(),
                "sw2-000001.json".into(),
                own.clone(),
            ],
            folded: vec!["ffold-000001.json".into()],
        };
        fs::write(
            day_path.join(FOLD_JOURNAL),
            serde_json::to_vec_pretty(&journal).unwrap(),
        )
        .unwrap();
        let archive_day = r.join(format!(".grimoire/writingdeck/ledger-archive/{day}"));
        fs::create_dir_all(&archive_day).unwrap();
        fs::rename(
            day_path.join("sw1-000001.json"),
            archive_day.join("sw1-000001.json"),
        )
        .unwrap();
        let own_before = fs::read(day_path.join(&own)).unwrap();
        // While another process still owns maintenance (and then stops without
        // finishing), the writer keeps its group instead of appending to a part
        // recovery is about to replace.
        // The owner keeps maintenance until the writer's non-blocking attempt
        // has run, then lets go while the writer waits for its shared lock.
        let ledger = r.join(".grimoire/writingdeck/ledger");
        let (held, wait) = std::sync::mpsc::channel();
        let (tried, release) = std::sync::mpsc::channel::<()>();
        let owner = std::thread::spawn(move || {
            let lock = DirLock::acquire(&ledger, true, false).unwrap().unwrap();
            held.send(()).unwrap();
            release.recv().unwrap();
            drop(lock);
        });
        wait.recv().unwrap();
        on_maintenance_attempt(move || {
            let _ = tried.send(());
        });
        let t = time(1, "2026-10-20T10:05:00Z", "UTC");
        writer
            .observe(&t, source(), Mode::Revision, count(), vec![])
            .unwrap();
        let refused = writer.flush();
        owner.join().unwrap();
        clear_maintenance_hook();
        assert!(refused.is_err(), "nothing may be saved into a folding day");
        assert!(
            !writer.complete,
            "totals read before another copy's fold no longer count as complete"
        );
        assert_eq!(writer.pending_count(), 1, "the group is retained");
        assert_eq!(fs::read(day_path.join(&own)).unwrap(), own_before);
        // With maintenance free, the writer finishes the fold first and saves the
        // group in a part recovery keeps.
        writer
            .flush()
            .expect("the writer saves after finishing the fold");
        assert_eq!(writer.pending_count(), 0);
        assert!(!day_path.join(FOLD_JOURNAL).exists());
        assert_eq!(fs::read(archive_day.join(&own)).unwrap(), own_before);
        let reopened = Ledger::load(&r);
        assert!(reopened.complete, "{}", reopened.warning);
        assert_eq!(r148_added(&reopened.known, day), 4);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r264f2_a_fold_never_hides_an_operation_id_shared_with_another_day() {
        let r = root("r264f2-ids");
        let day = "2026-10-20";
        write_part_file(&r, day, "sd", 1, vec![r148_entry("sd", day, 1)]);
        write_part_file(&r, day, "se", 1, vec![r148_entry("se", day, 1)]);
        // The same operation ID in a valid part of a later day.
        let other = "2026-10-21";
        write_part_file(&r, other, "sd", 1, vec![r148_entry("sd", other, 1)]);
        let mut l = Ledger::load(&r);
        assert!(!l.complete);
        assert!(l.warning.contains("conflict"), "{}", l.warning);
        let before = r148_tree(&r);
        assert!(l.fold_old_parts("2026-10-25").is_err());
        assert_eq!(r148_tree(&r), before, "nothing moves while IDs conflict");
        l.reload();
        assert!(!l.complete);
        assert!(l.warning.contains("conflict"), "{}", l.warning);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r264f3_one_maintenance_pass_reads_each_outside_part_once() {
        let r = root("r264f3-id-index");
        // Four past days, each with one part from the same two sessions, so every
        // day's batch shares session prefixes with every other day.
        let days = ["2026-10-01", "2026-10-02", "2026-10-03", "2026-10-04"];
        for (i, day) in days.iter().enumerate() {
            let n = i as u32 + 1;
            for session in ["sa", "sb"] {
                let mut entry = r148_entry(session, day, 1);
                entry.id = format!("{session}-{n}");
                write_part_file(&r, day, session, n, vec![entry]);
            }
        }
        let mut l = Ledger::load(&r);
        assert!(l.complete, "{}", l.warning);
        OUTSIDE_READS.with(|c| c.set(0));
        assert!(l.fold_old_parts("2026-10-25").unwrap());
        // The first day reads the other three days' six parts; later days reuse
        // them. Reading per batch took 6 + 4 + 2 = 12.
        assert_eq!(OUTSIDE_READS.with(std::cell::Cell::get), 6);
        l.reload();
        assert!(l.complete, "{}", l.warning);
        for day in days {
            assert_eq!(r148_added(&l.known, day), 2);
        }
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r264f3_a_fold_never_archives_a_part_an_old_writer_changed() {
        // An rc35 writer doesn't take the ledger lock. Its append can land on a
        // part before the fold archives it, or replace a part just moved.
        for late in [false, true] {
            let r = root(&format!("r264f3-old-writer-{late}"));
            let day = "2026-10-20";
            write_part_file(&r, day, "sa", 1, vec![r148_entry("sa", day, 1)]);
            write_part_file(&r, day, "sb", 1, vec![r148_entry("sb", day, 1)]);
            let day_path = r.join(format!(".grimoire/writingdeck/ledger/{day}"));
            let appended = {
                let mut second = r148_entry("sb", day, 5);
                second.id = "sb-2".into();
                let part = Part {
                    version: 1,
                    session: "sb".into(),
                    part: 1,
                    entries: vec![r148_entry("sb", day, 1), second],
                };
                serde_json::to_vec_pretty(&part).unwrap()
            };
            let edit = appended.clone();
            ARCHIVE_HOOK.with(|h| {
                *h.borrow_mut() = Some(Box::new(move |dir: &Path, name: Option<&str>| {
                    let target = dir.join("sb-000001.json");
                    let now = if late {
                        name.is_none()
                    } else {
                        name == Some("sb-000001.json")
                    };
                    if now {
                        fs::write(&target, &edit).unwrap();
                    }
                }));
            });
            let mut l = Ledger::load(&r);
            assert!(l.complete, "{}", l.warning);
            let folded = l.fold_old_parts("2026-10-25");
            ARCHIVE_HOOK.with(|h| *h.borrow_mut() = None);
            assert!(!folded.unwrap(), "the day is left for a later pass");
            assert!(!day_path.join(FOLD_JOURNAL).exists());
            assert_eq!(fs::read(day_path.join("sb-000001.json")).unwrap(), appended);
            assert!(day_path.join("sa-000001.json").is_file());
            let staged = fs::read_dir(&day_path)
                .unwrap()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().ends_with(FOLD_STAGING_EXT))
                .count();
            assert_eq!(staged, 0);
            l.reload();
            assert!(l.complete, "{}", l.warning);
            assert_eq!(
                r148_added(&l.known, day),
                7,
                "the appended edit still counts"
            );
            // With nothing changing, the next pass folds the day.
            assert!(l.fold_old_parts("2026-10-25").unwrap());
            l.reload();
            assert!(l.complete, "{}", l.warning);
            assert_eq!(r148_added(&l.known, day), 7);
            fs::remove_dir_all(r).unwrap();
        }
    }
    #[cfg(not(unix))]
    #[test]
    fn r264f3_off_unix_nothing_folds_without_a_real_lock() {
        let r = root("r264f3-no-unix-lock");
        let day = "2026-10-20";
        write_part_file(&r, day, "sa", 1, vec![r148_entry("sa", day, 1)]);
        write_part_file(&r, day, "sb", 1, vec![r148_entry("sb", day, 1)]);
        let mut l = Ledger::load(&r);
        assert!(l.complete, "{}", l.warning);
        let before = r148_tree(&r);
        assert!(!l.fold_old_parts("2026-10-25").unwrap());
        assert!(!l.fold_if_needed("2026-10-25").unwrap());
        assert_eq!(r148_tree(&r), before, "no part moves without maintenance");
        l.reload();
        assert!(l.complete, "{}", l.warning);
        assert_eq!(r148_added(&l.known, day), 2);
        fs::remove_dir_all(r).unwrap();
    }
    #[test]
    fn r264f2_a_fold_marker_always_fits_the_reader_bound() {
        let day = "2026-10-20";
        // 8,192 compatible one-entry parts with long session names fit the scan
        // budgets, but naming them all would make a marker over 1 MiB.
        let read: Vec<(String, Vec<Entry>)> = (0..8192u32)
            .map(|i| {
                let session = format!("{}{i:08}", "s".repeat(110));
                let entries = vec![r148_entry(&session, day, 1)];
                (format!("{session}-000001.json"), entries)
            })
            .collect();
        let all: Vec<String> = read.iter().map(|(n, _)| n.clone()).collect();
        let whole = FoldJournal {
            originals: all.clone(),
            folded: vec!["ffold-000001.json".into()],
        };
        assert!(serde_json::to_vec_pretty(&whole).unwrap().len() > statefile::MAX_BYTES);
        let plan = plan_fold(day, &read, "ffold")
            .unwrap()
            .expect("a smaller batch still folds");
        let marker = serde_json::to_vec_pretty(&plan.journal).unwrap();
        assert!(
            marker.len() <= statefile::MAX_BYTES,
            "{} bytes",
            marker.len()
        );
        let taken = plan.journal.originals.len();
        assert!(taken > 1 && taken < all.len(), "{taken}");
        assert_eq!(plan.journal.originals, all[..taken]);
        let folded: Vec<Entry> = plan
            .parts
            .into_iter()
            .flat_map(|(_, p)| p.entries)
            .collect();
        assert_eq!(r148_added(&folded, day), taken as u64);
    }
    #[test]
    fn r264f2_recovery_keeps_the_marker_until_replacements_are_valid_parts() {
        let day = "2026-10-20";
        let wrong = Part {
            version: 1,
            session: "fother".into(),
            part: 1,
            entries: vec![r148_entry("fother", day, 30)],
        };
        for (tag, bad) in [
            ("empty", Vec::new()),
            ("misnamed", serde_json::to_vec_pretty(&wrong).unwrap()),
        ] {
            let r = root(&format!("r264f2-replacement-{tag}"));
            let (day_path, originals, folded) = r148_crash_fixture(&r, day);
            let staged = day_path.join(format!("{folded}.{FOLD_STAGING_EXT}"));
            let good = fs::read(&staged).unwrap();
            let archive_day = r.join(format!(".grimoire/writingdeck/ledger-archive/{day}"));
            fs::create_dir_all(&archive_day).unwrap();
            fs::rename(
                day_path.join(&originals[0]),
                archive_day.join(&originals[0]),
            )
            .unwrap();
            fs::write(&staged, &bad).unwrap();
            let l = Ledger::load(&r);
            assert!(!l.complete, "{tag}: partial totals must not be complete");
            assert!(day_path.join(FOLD_JOURNAL).exists(), "{tag}: marker kept");
            assert!(day_path.join(&originals[1]).exists());
            assert!(day_path.join(&originals[2]).exists());
            assert!(!day_path.join(&folded).exists());
            assert_eq!(fs::read_dir(&archive_day).unwrap().count(), 1);
            // A valid replacement still finishes recovery.
            fs::write(&staged, &good).unwrap();
            let l = Ledger::load(&r);
            assert!(l.complete, "{tag}: {}", l.warning);
            assert_eq!(r148_added(&l.known, day), 30);
            assert!(!day_path.join(FOLD_JOURNAL).exists());
            fs::remove_dir_all(r).unwrap();
        }
    }
    #[test]
    fn r264f2_valid_empty_parts_fold_and_history_stays_available() {
        let r = root("r264f2-empty");
        let day = "2026-10-20";
        for i in 1..=FOLD_FILES as u32 {
            write_part_file(&r, day, &format!("sn{i}"), 1, vec![]);
        }
        let l = Ledger::load(&r);
        assert!(l.complete, "{}", l.warning);
        assert!(l.known.is_empty());
        let day_path = r.join(format!(".grimoire/writingdeck/ledger/{day}"));
        assert_eq!(fs::read_dir(&day_path).unwrap().count(), 1);
        assert_eq!(
            fs::read_dir(r.join(format!(".grimoire/writingdeck/ledger-archive/{day}")))
                .unwrap()
                .count(),
            FOLD_FILES
        );
        // Nonempty parts still fold as before beside them.
        let mut l = l;
        for i in 1..=2u32 {
            let session = format!("sv{i}");
            write_part_file(&r, day, &session, 1, vec![r148_entry(&session, day, 2)]);
        }
        assert!(l.fold_old_parts("2026-10-25").unwrap());
        l.reload();
        assert!(l.complete, "{}", l.warning);
        assert_eq!(r148_added(&l.known, day), 4);
        assert_eq!(fs::read_dir(&day_path).unwrap().count(), 1);
        fs::remove_dir_all(r).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn r264f3_flush_never_recovers_a_fold_through_a_linked_day() {
        let r = root("r264f3-linked-day");
        let outside = root("r264f3-linked-day-outside");
        fs::remove_dir(outside.join("manuscript")).unwrap();
        let day = "2026-10-20";
        let mut writer = Ledger::load(&r);
        // An interrupted fold that never moved an original, in a folder outside
        // the project. Recovery would roll it back by removing files.
        let (outside_day, _, folded) = r148_crash_fixture(&outside, day);
        let ledger = r.join(".grimoire/writingdeck/ledger");
        fs::create_dir_all(&ledger).unwrap();
        std::os::unix::fs::symlink(&outside_day, ledger.join(day)).unwrap();
        let before = r148_tree(&outside);
        let t = time(0, "2026-10-20T10:00:00Z", "UTC");
        writer
            .observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        assert!(writer.flush().is_err(), "a linked day is refused");
        assert_eq!(writer.pending_count(), 1, "the queued group is kept");
        assert_eq!(r148_tree(&outside), before, "nothing outside is touched");
        assert!(outside_day.join(FOLD_JOURNAL).exists());
        assert!(
            outside_day
                .join(format!("{folded}.{FOLD_STAGING_EXT}"))
                .exists()
        );
        // A real day directory still recovers as before.
        fs::remove_file(ledger.join(day)).unwrap();
        let (real_day, _, _) = r148_crash_fixture(&r, day);
        writer.flush().expect("a real day still recovers");
        assert_eq!(writer.pending_count(), 0);
        assert!(!real_day.join(FOLD_JOURNAL).exists());
        fs::remove_dir_all(r).unwrap();
        fs::remove_dir_all(outside).unwrap();
    }
    #[test]
    fn r264f3_flush_recovery_keeps_the_external_edit_check_for_parts_left_in_place() {
        let r = root("r264f3-writer-kept");
        let day = "2026-10-20";
        let mut writer = Ledger::load(&r);
        let t = time(0, "2026-10-20T10:00:00Z", "UTC");
        writer
            .observe(&t, source(), Mode::Drafting, count(), vec![])
            .unwrap();
        writer.flush().unwrap();
        let own = r.join(format!(
            ".grimoire/writingdeck/ledger/{day}/{}-000001.json",
            writer.session
        ));
        // An interrupted fold of three other parts that recovery rolls back,
        // leaving the writer's own part where it is.
        let (day_path, _, _) = r148_crash_fixture(&r, day);
        // Something outside this writer changes its part.
        let mut part: Part = serde_json::from_slice(&fs::read(&own).unwrap()).unwrap();
        part.entries[0].counts.added = 99;
        fs::write(&own, serde_json::to_vec_pretty(&part).unwrap()).unwrap();
        let edited = fs::read(&own).unwrap();
        let t = time(1, "2026-10-20T10:05:00Z", "UTC");
        writer
            .observe(&t, source(), Mode::Revision, count(), vec![])
            .unwrap();
        assert!(
            writer.flush().is_err(),
            "an outside edit to a part recovery kept is still a conflict"
        );
        assert!(
            !day_path.join(FOLD_JOURNAL).exists(),
            "the fold was recovered"
        );
        assert_eq!(writer.pending_count(), 1, "the group is kept");
        assert_eq!(fs::read(&own).unwrap(), edited);
        assert_eq!(
            fs::read_dir(&day_path).unwrap().count(),
            4,
            "no new part was started to get around the conflict"
        );
        fs::remove_dir_all(r).unwrap();
    }
}
